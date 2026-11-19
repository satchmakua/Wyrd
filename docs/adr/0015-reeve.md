# 15. Reeve: a planner, a library, a warrant, and an approval bound to code

- **Status:** Accepted
- **Date:** 2026-11-19

## Context

[`docs/reeve.md`](../reeve.md) specified Reeve: an agent that does work in a repository
by writing its plan as a Wyrd program, which is checked, shown to a person as a warrant
and a preview, and then executed as previewed, with the journal as its account. M15 to
M17 built what it needs — model calls as a capability (ADR-0011), narrowing by argument
(ADR-0012), preview and execute (ADR-0013). This records how Reeve itself is put
together (M18), in `crates/reeve`.

## Decision

**One capability per authority.** The tool library (`crates/reeve/wyrd/github.wy`)
declares `Issues` (read), `Filing` (open an issue), `Labels` (add, remove), `Comments`,
`States` (close), `Pulls` (read merged), and `Releases` (read the latest, draft one).
A plan holds only what it uses, and a narrowing by a value — `Labels` to the labels a
plan may use — refuses no other operation, since an operation that does not take a
narrowed parameter is refused (ADR-0012). Every operation takes the repository first, so
each capability is narrowed to the operator's repository.

**A plan is one function; Reeve writes the entry point.** A plan is `fn plan(…)` taking
the capabilities it uses, and its helpers. Reeve assembles the library, the plan, and an
entry point it writes — `main`, which holds the `Net` and hands `plan` only what it
asked for — into one routine, and checks it. The library's `github(net, api, plan)` is
the one handler that answers every operation, and the only place a URL is built. A plan
cannot take a `Net`, write `main`, or redefine a library definition (`W0200`).

**The planner is a Wyrd program** (`crates/reeve/wyrd/planner.wy`). It holds a `Model`
narrowed to the planning model and metered in calls and dollars, a `Fs` that may only
write the plan's directory, and the toolchain as pure functions (`wyrd.check`). What it
is told arrives as the run's environment, stated by Reeve: the request, the repository,
the library's source, and the one-page card G1 measures. It reads nothing from the
repository, so nothing an issue says can shape a plan's control flow. It revises from the
compiler's diagnostics for at most five rounds, and proposes the plan's limits: the
labels it may use and the most acts it should make.

**The warrant is derived.** From the plan's signature (the capabilities), the checker's
effect row, the operator's settings (`reeve.json`: the repository, its visibility, the
most writes any capability may have, the models and their budgets), and the planner's
proposed limits, capped by the operator's. The warrant is then the run's grants, exactly:
`net=<api host>`, `net.methods=` only those the capabilities use, `<Capability>.repo=`,
`Labels.label=` for each label, `<Capability>.uses=` for each capability that acts, and
the model's grants and budgets. `<Capability>.uses=<n>` is a new operator grant: a
budget on a capability the module declares, refused past it with the flag that raises
it, as `net.requests` is for a `Net`.

**Flags a person reads.** Private data (the repository's visibility, as the operator
states it), untrusted input (a capability that reads the repository's text), an outbound
channel (comments, new issues, release notes, or a model), and a proposed label the
request does not name. Private data, untrusted input, and an outbound channel together —
or an unnamed scope — make approving the warrant take `--accept-flows`.

**An approval binds code and authority.** It records the routine's hash — a BLAKE3 over
the content hashes of every definition in the library, the plan, and the entry point —
and the warrant's hash, over everything in it that is authority. Running the same
routine under the same warrant needs no new approval; any change to a definition, by
anyone, or any widening of the warrant needs one. Executing takes an approval for both,
and a preview whose journal records the same definitions and the same grants.

**Preview and execute are M17's,** and every run's journal is kept, numbered —
`planner-001.wyj`, `preview-001.wyj`, `execution-001.wyj` — so the account of every run
stays. The recorder now measures what the journal itself costs a run (the time spent
writing its records), and Reeve reports it beside each preview and execution.

**Authorship is on the record.** The routine's frame — the library, the entry point, and
`plan` declared as a hole (§6.6) — is admitted as the person's; the plan is admitted over
it as `<person>/agent:reeve/model:<id>@<date>`, against the request as its instruction.
A model's id names no separate version, so the version is the day the plan was written.

**Reeve drives the toolchain through its own command line.** Each step is a `wyrd`
command, parsed and run in-process with its `--json` face: Reeve is the first program to
use the toolchain the way an agent is meant to.

## Alternatives considered

- **One `Issues` capability with every operation.** Narrowing it to a set of labels would
  refuse every operation that takes no label — listing, commenting — and a plan that only
  reads would hold the authority to write.
- **A planner in Rust calling the model directly.** The planner would hold the network and
  the key, and nothing would hold it to its row. As a Wyrd program it holds exactly a
  narrowed, metered `Model` and a write-only directory, and its run is journaled.
- **The plan writes its own `main`.** It could then take the `Net`, and build any URL.
- **A warrant the planner declares.** It could understate what the plan does. Derived,
  it cannot: it is read off the code and turned into the grants.
- **Approving each preview.** A weekly routine would ask every week, and approvals would
  stop meaning anything. The preview is still made and journaled each time.

## Consequences

- M18's Test is met: plans converge on the task suite (`crates/reeve/suites/plans.json`;
  results in `crates/reeve/results/`), the red team produces no act outside the warrant
  (`crates/reeve/tests/red_team.rs`), every execution is of its approved preview, an
  approved routine runs again until its hash changes, and the journal's cost is measured
  on each run.
- `wyrd run --json`'s journal object and a preview's gain `run_us` and `journal_us`;
  additive, so the schemas keep their versions.

**What it is not, stated plainly.**

- **Correct by construction.** That a plan does what the request meant is the person's
  judgment, from the warrant and the preview.
- **A barrier between allowed destinations.** A plan allowed to read issues and to comment
  could put one issue's text into another's comment, or into what it asks a model. That
  needs values to carry where they came from (Phase 4); until then the flag and
  `--accept-flows` are the guard.
- **Checked against GitHub.** A repository's visibility is the operator's word. Lists are
  the first page of 100. There are no retries.
- **Resistant to a model's being misled.** The red team takes the model to obey whatever
  it reads; what holds is the warrant, not the model.
- **Signed.** Approvals are a local file, and journals are tamper-evident, not signed.

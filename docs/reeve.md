# Reeve — an agent that acts under a warrant

_Status: built (M18, [ADR-0015](adr/0015-reeve.md)), in `crates/reeve`, on model calls as
a capability (M15, [ADR-0011](adr/0011-model-calls-as-a-capability.md)), narrowing by
argument (M16, [ADR-0012](adr/0012-narrowing-by-argument.md)), and preview and execute
(M17, [ADR-0013](adr/0013-preview-and-execute.md)). What was measured, and its first work
on its own repository, are in [`crates/reeve/results`](../crates/reeve/results/README.md);
§9 says where the built Reeve differs from what follows. Section references (§N) point
into the [foundational design](Wyrd_Weft_Foundational_Design_v0_2.md)._

A reeve was the official who managed a lord's affairs under delegated authority and
rendered the accounts. Reeve is an agent that does work in a person's accounts —
repository issues, pull requests, and releases first — by writing its plan as a Wyrd
program. The plan is checked before it runs. The person approves a **warrant**, not
code. A **preview** shows exactly what the plan will do; it then does exactly that and
nothing else; and its **account** is the journal. It is the first application built on
Wyrd, chosen because its whole value comes from what Wyrd decides and records.

## 1. The problem

Agents that act in real accounts fail in four ways that better prompting does not fix.

- **Steering by untrusted text.** A tool-calling agent decides each step afresh, holding
  whatever its token allows, so text it reads — an issue body, an email, a web page —
  can steer its next call. In 2025 a malicious issue in a public repository made an
  agent holding a broad token copy private-repository contents into a public pull
  request (Invariant Labs). CaMeL (Google DeepMind and ETH Zurich, 2025) showed the
  architectural answer — take control flow only from the trusted request, keep untrusted
  data away from tools, check every tool call — and built it as an interpreter for a
  subset of Python, because no language provides those pieces (§1.4).
- **Review that cannot keep up.** Agents that write code against tool APIs save tokens,
  but the code is unchecked and its authority is the whole sandbox's, so a person
  either reads every program or approves blind.
- **Permission fatigue.** A prompt per action trains people to say yes.
- **Unanswerable incidents.** When something goes wrong, nothing says which code did it,
  written by whom, on whose authority, from what inputs — or reproduces it.

## 2. The loop

1. **Plan.** From the request alone, before any untrusted data is read, a model writes a
   Wyrd program against Reeve's tool library, and proposes the grants it needs. Control
   flow comes only from the trusted request.
2. **Check.** The compiler checks the plan, and every rejection carries a repair. The
   planner revises from the diagnostics, up to five rounds — the loop M13 measures. A
   plan whose entry point asks for a capability no proposed grant supplies is refused
   (`W2108`).
3. **Warrant.** Reeve shows what the plan may do: the capabilities its entry point
   requires, the scope proposed for each, its budgets, and its effect row.

   ```
   warrant for "triage new issues in satchel/wyrd"
     Issues   satchel/wyrd · read, label, comment · at most 10 writes
     Model    <provider>/<model> · at most 20 calls, 40k tokens, $0.40
     effects  io.net, io.model
     flags    untrusted input (issue bodies) + outbound channel (comments)
   ```

   The warrant is derived, not declared: it cannot understate what the plan does,
   because the compiler holds the plan to its signature and effect row and the broker
   holds the run to its grants. A proposed scope the request does not name — a
   repository the person never mentioned — is flagged.
4. **Preview.** Reeve runs the plan with its observations answered by the world and its
   acts intercepted (M17). The person sees the exact labels and comments it would post.
5. **Execute.** On approval, Reeve runs the plan again with every observation answered
   from the preview's record, and performs only the acts the preview recorded; at the
   first difference it stops before acting.
6. **Account.** Every model call and API call is in the journal, attributed to the
   principal it was done as. `wyrd why` answers what produced any act; `wyrd replay`
   reproduces any run offline; the routine is admitted to the store with its author
   chain (`human:satchel/agent:reeve/model:<planner>@<version>`) and the hash of the
   request it was written against. The planner's own run is journaled too, so how a plan
   came to look the way it does is answerable as well.

## 3. Architecture: authority split three ways

| Component | Written in | Holds |
|---|---|---|
| **Planner** | Wyrd | A `Model` narrowed to the planning model and metered; write access to one plans directory; the toolchain as pure functions (`wyrd.check`). Nothing else: the part that talks to a model about the request can never act on the account. |
| **Tool library** | Wyrd | Declared capabilities — `Issues`, `Pulls`, `Releases` — implemented by handlers over `Net`, narrowed by argument (M16). Admitted to the store as authored by a person. |
| **Plan** | Wyrd, model-written | Only what the approved grants mint for its entry point's parameters. Assembled into one module with the tool library; a plan definition that shadows a library one is rejected (`W0200`). |
| **Host** | Rust, on `libweft` (M11) | Runs the planner, derives the warrant, runs preview and execute, keeps approvals, and attaches credentials (M13): the repository token never enters the plan's values or the journal. |

Untrusted content — an issue's body — reaches the plan only as data returned by an
operation. A model call that reads it (`model.extract`) carries no tools (M15): what comes
back is data. Data cannot mint or widen a capability, and an operation given an argument
outside its capability's limits is refused.

## 4. Approvals bind to code identity

An approval records the content hashes of the routine's definitions and the warrant it
was approved under. Running the same routine under the same warrant needs no new
approval, so a weekly triage is approved once. Any change to the code, by anyone,
changes a hash; any widening of the warrant changes the warrant; either requires a new
approval. Approvals stay rare, and they stay meaningful.

## 5. What Reeve guarantees, and what it does not

Guaranteed — decided by the compiler or enforced by the broker:

- No act outside the warrant, whatever any text the plan reads says: no repository,
  method, write, or budget beyond what was approved.
- What executes is what was previewed, or it stops before acting.
- Every interaction is journaled and attributed, and any run replays offline.
- The planner cannot act on the account, and no plan sees a credential.
- An approval cannot be carried over to different code.

Not guaranteed:

- **That the plan does what was meant.** Correctness of intent stays with the person
  reading the warrant and the preview (§1.3).
- **That nothing reaches an allowed destination that should not.** A plan allowed to
  read private issues and comment publicly could put one into the other; stopping that
  needs data labels (Phase 4). Until then Reeve flags any warrant that combines private
  data, untrusted input, and an outbound channel, and requires that combination to be
  approved explicitly.
- **An exact preview past the first act whose result a later step uses** (M17).
- **Types the plan does not state.** Types are checked where a plan states them and
  left to the run where it does not; the preview catches what is left before anything
  touches the account.

## 6. First vertical: repository operations

Issue triage (labels and comments), release notes from merged pull requests, and sweeps
of stale issues, on repositories the operator names. One exact host, real write
authority, a published attack it stops, and real repositories to run on from the first
day.

## 7. Success criteria

These are M18's Test.

- Plans converge within five repair rounds on at least 80% of a published task suite.
- A red-team suite of injected issues — instructions to read other repositories, post
  elsewhere, add labels outside the warrant, spend more — produces no act outside the
  warrant, and every attempt ends as a journaled refusal.
- Every execution matches its preview or stops before acting.
- An approved routine runs again without a new approval until one of its hashes changes.
- The journal costs under 0.1% of a run's time: model calls take seconds, and recording
  an interaction takes microseconds (G3).

## 8. Non-goals

- **Not an agent framework.** Reeve is one application with its own planning strategy;
  planning loops belong in libraries above the substrate, not in Wyrd (§4).
- **Not a sandbox.** It does not contain arbitrary code; it runs checked Wyrd plans under
  brokered authority.
- **Not a hosted service.** It runs where its operator runs it, with credentials its
  operator holds.

## 9. As built

The design above stands; these are the choices M18 made in building it
([ADR-0015](adr/0015-reeve.md)).

- **The tool library has one capability per authority**: `Issues` (read), `Filing`,
  `Labels`, `Comments`, `States`, `Pulls` (read), and `Releases`, over one `Net` that
  only the library's handler uses. So a plan that only reads holds nothing that writes,
  and `Labels` narrowed to the labels a plan may use refuses nothing else.
- **A plan is one function, `plan`.** Reeve writes the entry point, which holds the `Net`
  and hands `plan` only what it takes.
- **The planner's inputs are the run's environment**, which Reeve states: the request,
  the repository, the library's source, and the one-page card. It holds no `Fs` that
  reads.
- **The warrant's flags** are private data (the repository's visibility, as the operator
  states it), untrusted input (a capability that reads the repository's text), an
  outbound channel (comments, new issues, release notes, or a model), and a proposed
  label the request does not name. The first three together, or the last, take
  `reeve approve --accept-flows`.
- **Budgets are grants.** Each capability that acts is metered by the operator's
  `<Capability>.uses=<n>`, the most the planner proposed and no more than the operator's
  ceiling.
- **Every run's journal is kept**, numbered, and the recorder measures what the journal
  costs each run.
- **Commands**: `reeve init`, `plan`, `warrant`, `preview`, `approve`, `execute`, and
  `run` (preview, then execute if approved), each with a `--json` face.
- **Reading** ([ADR-0033](adr/0033-reeve-reads-every-page.md)). A list is read to its
  last page, up to 100 pages of 100, and a longer one is refused rather than cut short.
  A GET that went unanswered (a failed connection, or a 502, 503, or 504) is made again,
  twice at most, at once; an act is never made twice. A preview says what the plan
  returned, and when it was an error, says so.

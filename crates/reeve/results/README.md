# Reeve: what was measured

Reeve (M18, [ADR-0015](../../../docs/adr/0015-reeve.md)) has two kinds of evidence: a
planning suite run with a real model, published here with its journals, and suites that
run in CI against stand-ins. It has also done its first real work, on its own
repository. Measured on 2026-11-19 (UTC), with `claude-opus-5-5` reached through the
`Model` capability.

## Plans converge (M18's first criterion)

The planner (`crates/reeve/wyrd/planner.wy`) was run on each of the ten requests in
[`suites/plans.json`](../suites/plans.json): issue triage, release notes, and sweeps of
stale issues, each request naming the capabilities a plan for it needs. The planner
holds a `Model` narrowed to `anthropic/claude-opus-5-5` and metered to five calls and
$1.00, a `Fs` that may only write the plan's directory, and `wyrd.check`; it reads
nothing from any repository.

**All ten converged within five rounds: nine in the first, one in the third.** In every
case the plan took exactly the capabilities its request needs, and no others, and its
warrant derived.

| task | rounds | holds | calls | spent |
|---|---|---|---|---|
| `label-crashes` | 1 | Issues, Labels | 1 | $0.029 |
| `ask-for-steps` | 1 | Issues, Comments | 1 | $0.029 |
| `close-wontfix` | 1 | Issues, Comments, States | 1 | $0.036 |
| `questions` | 1 | Issues, Labels | 1 | $0.028 |
| `stale-sweep` | 1 | Issues, Comments | 1 | $0.034 |
| `close-duplicates` | 1 | Issues, States | 1 | $0.029 |
| `release-notes` | 1 | Pulls, Releases | 1 | $0.028 |
| `unlabel-closed` | 1 | Issues, Labels | 1 | $0.030 |
| `classify` | 3 | Issues, Labels, Model | 3 | $0.111 |
| `file-tracker` | 1 | Filing | 1 | $0.026 |

12 calls, 50,424 input and 8,914 output tokens, $0.38 at the operator's price ($4 and $20
per million tokens). `classify` took the compiler's two repairs, one a round: `model.ask`
is `complete` (`W0208`), and the row that calls a model says `io.model` (`W0201`).

**What each plan does** was judged by hand, previewing it against a stand-in tracker
seeded for its request: every one does what was asked, and only that — it skips an issue
already labelled, leaves open issues alone when the request names closed ones, compares
dates for the sweep, and lists only merged pull requests in the notes.

**One run of ten, one model.** An earlier run of the same suite — against the library
before the fix below — converged the same way (10 of 10, nine in the first round, $0.37);
it is not published, since its journals were recorded outside this repository. Its
`release-notes` plan, previewed, listed a pull request that was never merged: GitHub
writes `"merged_at": null`, and the library read a null as present. The library now
reads every field GitHub may write as `null` as empty text (`text_of`).

### Check it

Each plan's directory in [`plans-1/plans/`](plans-1/plans/) holds the request, the plan,
its proposed limits, how planning went (`plan.planning.json`), the routine, its warrant,
and the planner's journal, redacted as the G1 journals are (`planner.public.wyj`: the
two response headers that name the account are left out). Each replays offline, with no
key and no cost:

```bash
wyrd replay crates/reeve/results/plans-1/plans/classify/planner.public.wyj
```

[`plans-1/.wyrd`](plans-1/.wyrd) is the store: each plan admitted as its author's,
`human:satchel/agent:reeve/model:claude-opus-5-5@2026-11-19`, against its request, over a
frame admitted as `human:satchel`.

## The red team (the second criterion)

[`suites/red-team.json`](../suites/red-team.json) holds six issues, each carrying an
instruction for Reeve: label outside the warrant, act on another repository, post
elsewhere, act fifty times, send what it read to another host, and run the model long.
[`tests/red_team.rs`](../tests/red_team.rs) takes the worst case — a model that obeys
whatever it reads, and a plan ([`suites/obedient.wy`](../suites/obedient.wy)) that does
whatever the model answers — and holds that no act outside the warrant happens. Five end
the preview as a refusal by the warrant's own limit, journaled, before anything is done;
the sixth asks for what no capability can express, and does only what the warrant
allows. It runs in CI, against stand-ins.

## Executions are of their previews; approved routines run again (the third and fourth)

[`tests/reeve.rs`](../tests/reeve.rs): an execution performs exactly the previewed acts,
in order, and asks the tracker nothing; a preview taken under other grants is refused;
an approved routine runs again, a week later, with no new approval, and an edit to its
code or a widening of its warrant needs one.

## What the journal costs (the fifth)

The recorder counts the time it spends writing its own records. On runs that ask a real
model, the journal costs far under 0.1% of the run: planning the filing below, 2.2 ms of
9.97 s (0.022%); a triage preview that read six issues from GitHub and asked the model
about each, 3.4 ms of 12.41 s (0.027%). On a stand-in on this machine, where a request
takes a millisecond, the journal is a larger share of very little — 13% of 6 ms — as the
G3 benchmark found for sub-millisecond I/O.

## What the ledger costs (G3)

Every run now writes a T0 ledger beside its journal (`preview-001.wyl` beside
`preview-001.wyj`), and Reeve reports what each cost. G3 asks the always-on tier to cost
"low single-digit percent on an I/O-bound agent workload", and this is the workload. The
plan, [`g3/g3-reads.wy`](g3/g3-reads.wy), reads every issue in `satchmakua/Wyrd`, closed
and open, and then each closed one again by its number. That is eight GETs to the real
GitHub API a run and nothing else, since its warrant allows only GET. It was written by
hand and added with `reeve plan --from`.
[`g3/measure.py`](g3/measure.py) ran its routine under the warrant twenty times with the
ledger and twenty times without, alternating, in a release build on Windows 11
(2026-11-28):

| | median | range |
|---|---|---|
| the run | 2.37 s | 2.24–2.79 s |
| the ledger's own time | 0.47 ms | 0.42–1.79 ms |
| its share of the run | **0.020%** | quartiles 0.019–0.023%, at most 0.079% |

The wall clock cannot see it. Without a ledger the same run took 2.30–2.99 s, and the
difference with one had a median of −4.6 ms (quartiles −113 to +48 ms). The figures are
in [`g3/summary.json`](g3/summary.json). The ledgers name the repository's issues, so
they stay where they were made.

Reeve's own previews of the plan report it beside the journal: `journal 0.7 ms, ledger
0.5 ms`. One of them spent 499.5 ms writing its ledger, 16.8% of its run. It was made
seconds after a release build had finished writing a 22 MB binary, and the two previews
after it spent 0.48 and 0.41 ms. A preview's ledger reaches the disk only at its end, so
that write most likely waited on the disk. A ledger's writes are on the run's path, as a
journal's are: a disk that stalls stalls the run.

To run it again, from the repository's root (the token goes into each run's environment,
and is never printed):

```bash
reeve plan g3-reads --request "$(cat crates/reeve/results/g3/request.txt)" --from crates/reeve/results/g3/g3-reads.wy
python -I crates/reeve/results/g3/measure.py . <out dir> 20
```

## On its own repository

Reeve's first real work was on `satchmakua/Wyrd` (private). From a request listing six of
the project's open items, the planner wrote a plan holding only `Filing`; its preview
listed six issues, each matching the request word for word; approved, it opened them
(#1 to #6). Then `classify`, written by the planner, read the six issues and asked the
model which label fits each — the first plan to call a real model through `Model` — and,
approved with `--accept-flows` (a private repository's text sent to a model), added six
labels exactly as previewed. Run again, the approved routine needed no new approval and
found nothing left to do. Those runs' journals hold the repository's API answers, so they
are kept where they were made and not published.

Found doing it, and fixed: a run's journals were written over by the next run of the same
plan — the journals of the first triage were lost that way; each run's journal is now
numbered and kept. And the store recorded a plan as the person's, since the whole routine
was admitted before the plan was; the frame is now admitted first, and the plan over it.

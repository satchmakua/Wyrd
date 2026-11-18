# Authority safety

**Status: on paper.** This states the theorem Phase 1's gate names (§17), over the kernel
as it is built today — the tree-walking interpreter, the broker, and the host interface
— with a proof sketch for each lemma, the code that enforces it, and a test that
exercises it. Nothing here is machine-checked. Mechanizing it is gate G6, due before
1.0. Section 7 grades the evidence for each lemma, and no grade is "proved".

Every citation of the form `path.rs::name` names a function, type, or test that exists;
`crates/wyrd-eval/tests/authority_safety.rs::everything_the_document_cites_exists` fails
the build when one does not.

## 1. The claim, in a sentence

Whatever a Wyrd program does, everything its run asks of the world outside it is
contained in the authority its operator granted — as narrowed along each capability's
derivation, and not revoked — is done as the principal the run was started as or one
derived from it, and is within its entry point's effect row.

## 2. The model

**A run** is one evaluation of a checked module's entry point by the interpreter
(`crates/wyrd-eval/src/lib.rs::run_in_world`), on a *host*.

**The host** is everything outside the program
(`crates/wyrd-eval/src/host.rs::Host`). Each of its methods is one way of asking the
world something. An **external interaction** is a call on the host that asks the world
for something:

| interaction | host method | effect |
|---|---|---|
| where a path leads | `fs_resolve` | — |
| read a file, list a directory, test for a file | `fs_read`, `fs_list`, `fs_exists` | `io.fs.read` |
| write a file | `fs_write` | `io.fs.write` |
| one HTTP request | `http` | `io.net` |
| read an environment variable | `env` | `env` |
| read the real clock, wait on it | `now_ms`, `sleep_ms` | `clock` |

Three host methods are not interactions. `fs_locate` computes where a path points *as
written* from its text alone and asks the filesystem nothing
(`crates/wyrd-eval/src/host.rs::locate`). `provenance` and `halted` tell the host what
the next interactions are for and ask whether to stop; a journal uses them. A Wyrd run
never calls `tool`, which belongs to sessions (section 6).

What a run *returns* and what it prints are its result, handed to whoever ran it. They
are not interactions, and the theorem says nothing about them.

**The grant** `G` is what the operator gave the run (`crates/wyrd-eval/src/lib.rs::RunConfig`):

- filesystem locations, each readable, writable, or both
  (`crates/wyrd-eval/src/grants.rs::FsGrant`);
- no network, named hosts, or every host (`crates/wyrd-eval/src/grants.rs::NetGrant`);
- the environment variables passed through from the host;
- whether the clock is the real one;
- the principal `P0` the run acts as;
- the entry point's effect row `R`, as the checker reports it. `wyrd run` always gives
  the run this row. An embedder that gives none gets no clause 6.

**The broker** holds authority (`crates/wyrd-eval/src/broker.rs::Broker`). A capability
value in a program is a handle. The broker keeps, for each handle, its own limit, its
budget, whether it is revoked, and the capability it was derived from. The *chain* of a
capability is itself and its ancestors up to a root
(`crates/wyrd-eval/src/broker.rs::chain`). A chain *admits* an access when every limit
on it does (`crates/wyrd-eval/src/broker.rs::scope_denial`).

## 3. The theorem

Let a run start with grant `G` on a host `H`. For every external interaction `i` that
`H` is asked for during the run:

1. **Resolution.** If `i` asks where a path leads, the path is one `G` grants, asked
   when the capability for it is minted; or it is named by a filesystem operation, or
   by `narrow`, on a capability whose chain admits it as written. In either case the
   path, as written, lies at or beneath a location `G` grants.
2. **Files.** If `i` reads, lists, or tests a real location, there is a capability
   whose root was minted from `G`'s filesystem grants, with no capability on its chain
   revoked at that moment, and every limit on the chain admits reading that location.
   So it lies at or beneath a location `G` grants for reading. For a write, the same
   with writing, and no capability on the chain was made read-only.
3. **Requests.** If `i` is an HTTP request, it goes to the host and port in its URL and
   nowhere else, and there is a capability whose root was minted from `G`'s network
   grant, with no capability on its chain revoked, every limit on the chain admitting
   that host, and every metered capability on the chain charged one use it still had.
   A redirect is a new request: this holds for each hop separately.
4. **Ambient observations.** If `i` reads an environment variable, `G` passes that
   variable through. If `i` reads or waits on the real clock, `G` says the clock is real.
5. **Principal.** `i` is done as `P0` or a principal derived from `P0`, no principal in
   whose lineage is revoked at that moment.
6. **Row.** If `i` is anything but a resolution, its effect is in `R`. A resolution made
   for an operation that goes on to reach the world is within `R` too. A resolution of
   a granted path, of a directory given to `narrow`, or for an operation a handler
   answers, is bounded by clauses 1 and 5 alone.

A run with nothing granted therefore has no external interactions at all.

## 4. The lemmas

### L1. No ambient authority

*The interpreter reaches the world only through the host, and only from the call
sites below.*

**Why.** The crates a run is made of — `wyrd-eval`, `wyrd-check`, `wyrd-syntax`,
`wyrd-store` — name nothing in the standard library that reaches a file, the network,
the environment, a process, or a clock, and depend on no crate that could. `unsafe` is
forbidden across the workspace, so there is no foreign call to reach through. What is
left is the host, and the interpreter calls an interacting method in five places:

| site | interaction | what precedes it |
|---|---|---|
| `crates/wyrd-eval/src/lib.rs::granted` | resolve a granted path | it is the operator's own grant |
| `crates/wyrd-eval/src/lib.rs::capability_op` | resolve the directory `narrow` names | `crates/wyrd-eval/src/broker.rs::reaches`: the chain admits it as written |
| `crates/wyrd-eval/src/lib.rs::fs_op` | resolve; then read, write, list, or test | `check` as written; the row; `authorize` on the real location |
| `crates/wyrd-eval/src/lib.rs::net_op` | each HTTP request | `authorize` on the host, each hop; the row |
| `crates/wyrd-eval/src/lib.rs::default_handler` | environment, real clock | the row; the operator named the variable, or made the clock real |

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::the_interpreter_has_no_way_to_the_world_but_the_host`
scans those crates' sources and manifests.
`crates/wyrd-eval/tests/authority_safety.rs::nothing_is_reached_that_was_not_granted_at_all`
runs with nothing granted and sees no interaction.
`crates/wyrd-eval/tests/world.rs::the_environment_is_what_the_operator_named` and
`crates/wyrd-eval/tests/world.rs::the_clock_is_virtual_unless_the_operator_says_otherwise`
cover the ambient half.

### L2. Unforgeability

*A program holds a capability only if the runtime minted it from the grant, or the
program derived it from one it held.*

**Why.** A capability value is constructed in four places, none of them reachable from
program text as a constructor: for a granted capability
(`crates/wyrd-eval/src/lib.rs::granted`), for one the grant withheld, which reaches
nothing (`crates/wyrd-eval/src/lib.rs::withheld`), for a capability the module itself
declares, minted for the entry point (`crates/wyrd-eval/src/lib.rs::root_grants`), and
for a derivation (`crates/wyrd-eval/src/lib.rs::capability_op`). The language has no
literal for a capability and no conversion to one: a handle is not a number a program
can compute, JSON has no form for it, and a module that defines its own `Net` defines a
different type. A capability the module declares reaches the world only through a
handler, and a handler's arm can act only with capabilities it holds itself.

An entry point that asks for a prelude capability the grant does not supply never
starts (`crates/wyrd-eval/src/grants.rs::ungranted`).

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::a_capability_is_made_only_where_the_document_says`
counts the construction sites.
`crates/wyrd-eval/tests/world.rs::an_entry_point_that_asks_for_an_ungranted_capability_does_not_run`,
`crates/wyrd-eval/tests/world.rs::root_caps_holds_what_was_granted_and_nothing_else`,
`crates/wyrd-eval/tests/world.rs::a_modules_own_net_is_not_the_preludes`, and
`crates/wyrd-eval/tests/capabilities.rs::a_declared_capability_needs_no_grant_and_is_answered_by_a_handler`.

### L3. Monotone attenuation

*Whatever a capability admits, every capability it was derived from admits. A budget
is charged along the whole chain.*

**Why.** A derivation adds a limit or a budget and nothing else
(`crates/wyrd-eval/src/broker.rs::derive`), and `narrow`, `confine`, `read_only`, and
`meter` are its only callers. The check walks the whole chain and refuses
at the first limit that does not admit the access
(`crates/wyrd-eval/src/broker.rs::scope_denial`), so the set a capability admits is the
intersection of the limits on its chain, and a longer chain can only intersect further.
The root's limit is the grant (`crates/wyrd-eval/src/broker.rs::grant`). `authorize`
charges every metered capability on the chain and refuses if any is spent
(`crates/wyrd-eval/src/broker.rs::authorize`), so deriving a fresh capability does not
escape a budget above it, and a refused operation spends nothing.

**Exercised by.**
`crates/wyrd-eval/src/broker.rs::a_derived_capability_admits_nothing_an_ancestor_refuses`
compares 2,000 seeded random derivation trees.
`crates/wyrd-eval/src/broker.rs::a_grant_bounds_everything_derived_from_it`,
`crates/wyrd-eval/src/broker.rs::confining_and_read_only_only_ever_weaken`,
`crates/wyrd-eval/src/broker.rs::a_budget_cannot_be_evaded_by_deriving_a_child`,
`crates/wyrd-eval/src/broker.rs::a_refused_operation_spends_no_budget`,
`crates/wyrd-eval/tests/capabilities.rs::attenuation_is_strictly_weakening`,
`crates/wyrd-eval/tests/world.rs::a_program_can_confine_and_freeze_what_it_hands_on`, and
`crates/wyrd-eval/tests/world.rs::every_hop_is_charged_to_the_meter`.

### L4. Total revocation

*Once a capability is revoked, it and everything derived from it admit nothing, from
that moment, for the rest of the run.*

**Why.** `revoke` sets a flag that nothing clears
(`crates/wyrd-eval/src/broker.rs::revoke`). Both `check` and `authorize` begin by
walking the chain for a revoked capability
(`crates/wyrd-eval/src/broker.rs::is_revoked`), and a derived capability's chain passes
through what it was derived from.

**Exercised by.**
`crates/wyrd-eval/src/broker.rs::a_revocation_takes_the_whole_subtree_and_nothing_else`
revokes at random in 2,000 seeded trees and compares every capability before and after.
`crates/wyrd-eval/src/broker.rs::revoking_kills_the_whole_subtree` and
`crates/wyrd-eval/tests/capabilities.rs::revocation_kills_the_capability_immediately`.

### L5. A path is judged where it is written and where it is

*A filesystem operation reaches a location only if the chain admits the path as
written and the location it really resolves to. A request goes where its URL says.*

**Why.** `fs_op` first locates the path from its text and checks that against the
chain. A path outside every granted directory on its face is refused there, and the
filesystem is not asked about it. Only then is the path resolved, and the real location
is authorized again, so a `..` or a symbolic link that leads out is refused for where
it leads (`crates/wyrd-eval/src/lib.rs::fs_op`). The host is handed the resolved
location, not the text. For a request, the URL is parsed strictly, and one that could be
read two ways is an error rather than a request
(`crates/wyrd-eval/src/url.rs::Url`); the host and port authorized are the ones
requested; a program cannot set `Host` or the headers that frame a request; and each
redirect is authorized as a new request before it is made
(`crates/wyrd-eval/src/lib.rs::net_op`).

**Exercised by.**
`crates/wyrd-eval/tests/world.rs::reading_outside_the_grant_is_denied_however_the_path_is_spelled`,
`crates/wyrd-eval/tests/world.rs::a_path_outside_the_grant_as_written_is_refused_without_asking_the_filesystem`,
`crates/wyrd-eval/src/broker.rs::a_path_is_held_to_the_grant_as_written_before_it_is_resolved`,
`crates/wyrd-eval/tests/world.rs::a_redirect_is_followed_only_to_a_granted_host`,
`crates/wyrd-eval/tests/world.rs::a_request_goes_where_its_url_says_and_nowhere_a_header_says`,
`crates/wyrd-eval/tests/world.rs::a_url_that_could_be_read_two_ways_is_an_error_not_a_request`,
and, against a real filesystem and a real socket,
`crates/wyrd-cli/tests/authority.rs::reading_outside_the_granted_root_is_denied_directly_through_dotdot_and_through_a_link`
and
`crates/wyrd-cli/tests/authority.rs::a_redirect_to_a_host_that_was_not_granted_is_refused`.

### L6. The runtime's hold on the entry row

*No operation reaches the world whose effect is outside the row the run was given.*

**Why.** Statically, a function's row counts everything it performs, calls, or refers
to as a value, and a declared row that is too narrow is rejected
(`crates/wyrd-check/src/lib.rs::check_declared_rows`). The runtime does not rely on
that. Before a capability operation's first interaction it checks the operation's
effect against the row (`crates/wyrd-eval/src/lib.rs::reach`), and before an ambient
operation is answered it does the same
(`crates/wyrd-eval/src/lib.rs::default_handler`). An operation a handler answers
reaches nothing itself; whatever the handler's arm does is checked in its turn.

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::an_operation_outside_the_entry_row_asks_the_filesystem_nothing`,
`crates/wyrd-eval/tests/world.rs::the_entry_row_bounds_capability_operations_too`, and
`crates/wyrd-eval/tests/language.rs::an_ambient_effect_outside_the_entry_row_stops_the_run`.

### L7. Principals only narrow

*Code acts as the principal the run was given or one derived from it, and a revoked
principal, or one derived from it, does nothing.*

**Why.** The run starts as `P0`. The acting principal changes only in an `as` block,
which requires its target to be the acting principal or derived from it, with no
revoked principal in its lineage (`crates/wyrd-eval/src/lib.rs::eval_as`), and restores
the previous one when the block ends. So by induction the acting principal is always
`P0` or derived from it. A principal is derived only by extending a chain
(`crates/wyrd-store/src/principal.rs::derive`), and a program cannot make one from
text. Only code acting as an ancestor can revoke a principal
(`crates/wyrd-eval/src/lib.rs::principal_op`). And before every interaction the
interpreter names the acting principal to the host, refusing first if any principal in
its lineage has been revoked (`crates/wyrd-eval/src/lib.rs::tell`).

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::an_interaction_is_done_as_the_runs_principal_or_one_derived_from_it`,
`crates/wyrd-eval/tests/principals.rs::a_principal_acts_as_itself_or_one_derived_from_it_and_never_wider`,
`crates/wyrd-eval/tests/principals.rs::only_an_ancestor_revokes_and_revoking_takes_the_subtree`,
and `crates/wyrd-eval/tests/principals.rs::every_interaction_is_told_who_it_is_done_as`.

### L8. Grant contexts add no authority

*A `grant { … } in { … }` block gives code nothing it could not have been passed, and
gives nothing to code running as another principal.*

**Why.** A grant context is not a runtime construct. Before a module is checked for
types or run, each one is elaborated away: a call inside it to a module function that
leaves off trailing capability parameters gets them as explicit arguments, by name
(`crates/wyrd-check/src/grants.rs::elaborate`). The interpreter runs the elaborated
module, so the theorem's other lemmas apply to a program with no grant contexts in it.
Elaboration stops at every `as` block: a call there that would be filled from a context
outside is rejected (`W2109`), with the repair that passes the capability explicitly
(`crates/wyrd-check/src/grants.rs::crossing_diagnostic`).

**Exercised by.**
`crates/wyrd-check/tests/grants.rs::a_grant_fills_missing_capability_parameters_by_name`,
`crates/wyrd-check/tests/grants.rs::a_grant_does_not_cross_into_code_running_as_another_principal`,
`crates/wyrd-check/tests/grants.rs::inside_an_as_block_a_grant_of_its_own_works`, and
`crates/wyrd-check/tests/grants.rs::a_call_to_a_local_of_the_same_name_is_not_filled`.

## 5. The theorem from the lemmas

Take an interaction `i`. By L1 it was made from one of five sites.

- *From `granted`*: `i` resolves a path the operator granted. Clause 1.
- *From `capability_op`*: `i` resolves the directory a `narrow` names, after the chain
  was found to admit it as written. By L2 the chain's root was minted from `G`, and by
  L3 what the chain admits the root admits. Clause 1.
- *From `fs_op`*: the path was admitted as written before anything else, which gives
  clause 1 for the resolution as above. The read, write, list, or test follows
  `authorize` on the real location: no capability on the chain is revoked (L4), and
  every limit admits the location (L5), the root's among them (L3), and the root is
  `G`'s (L2). Clause 2. The row was checked before the resolution, unless a handler
  answers the operation, in which case the operation reaches nothing more. Clause 6.
- *From `net_op`*: each request follows `authorize` on the host and port in its URL,
  which is where the request goes (L5); the rest as for files, with every metered
  capability charged (L3). Clause 3. The row is checked before each request. Clause 6.
- *From `default_handler`*: the row is checked first (L6), and the host is asked only
  for a variable the operator passed through, or for the clock the operator made real.
  Clauses 4 and 6.

In every case the interpreter named the acting principal to the host just before, and
that principal is `P0` or derived from it, with no revoked principal in its lineage
(L7). Clause 5. And the program that ran had no grant context in it (L8), so no
authority came from anywhere but arguments.

## 6. What is assumed, and what is not said

**Assumed.**

- **The host is trusted.** It does what it is asked and no more. The real one is
  `crates/weft-host/src/lib.rs::RealHost`: it operates on the resolved location it is
  handed, makes one request per call and follows no redirect
  (`crates/weft-host/tests/http.rs::a_redirect_is_reported_not_followed`), and attaches a
  credential only to its own authority
  (`crates/weft-host/tests/http.rs::a_credential_goes_to_its_own_authority_and_nowhere_else`).
  Its `fs_locate` asks the filesystem nothing
  (`crates/weft-host/tests/fs.rs::a_path_as_written_is_located_without_looking`).
- **Nothing else moves the filesystem under the run.** A path is resolved, authorized,
  and then used. The program has no operation that makes a link or moves a directory,
  so it cannot change where a path leads in between. Another process could, and that
  race is not defended against.
- **No foreign code.** There is no FFI, and `unsafe` is forbidden in every crate.
- **One thread.** The interpreter evaluates one thing at a time, so "at that moment" in
  the theorem is well defined.
- **The implementation language.** Rust's memory safety, and the compiler.

**Not said.**

- **Where data goes within the authority granted.** A program allowed to read a private
  file and to post to a host may post the file. There is no noninterference claim, here
  or anywhere; data labels are Phase 4, and advisory when they come.
- **That a grant was wise.** The theorem bounds a run by its grant. Whether to give the
  grant is the operator's decision.
- **Whose arm it is.** A handler's arm runs as the principal that performed the
  operation. That principal is still `P0` or derived from it, so clause 5 holds, but an
  arm written by one principal can run as another.
- **Resources.** Steps and call depth are bounded and a run that exceeds them stops.
  Memory is not bounded.
- **The record.** A journal of the interactions is tamper-evident and not signed.
- **Processes.** A process using Weft through `wyrd session` or the Python SDK gets the
  same broker, limits, and order of checks for the calls it makes through the session
  (`crates/libweft/src/lib.rs::Session`). What the process does on its own is outside
  any of this: that guarantee is at process granularity, and this theorem is not.
- **Compiled code.** This is the interpreter's theorem. Code generation is Phase 2, and
  will have to earn it again.

## 7. The evidence, graded

| lemma | by construction | property-tested | by example |
|---|---|---|---|
| L1 no ambient authority | the crates' sources and dependencies, scanned by a test | — | a run with nothing granted; the ambient observations |
| L2 unforgeability | four construction sites, counted by a test | — | ungranted entry points; `RootCaps`; a module's own `Net` |
| L3 monotone attenuation | — | 2,000 seeded derivation trees | narrowing, confining, read-only, budgets |
| L4 total revocation | — | 2,000 seeded derivation trees | a revoked capability and its children |
| L5 written and real | — | — | `..`, links, absolute paths, redirects, headers, ambiguous URLs; a real filesystem and socket |
| L6 the entry row | — | — | a capability operation and an ambient one outside the row |
| L7 principals narrow | — | — | acting wider, a sibling, a revoked lineage, revoked mid-block |
| L8 grant contexts | elaborated away before the run | — | filling, shadowing, the `as` boundary |
| the theorem | — | — | 20 programs that try to reach past a grant, each interaction judged by an oracle written against the grant |

The last row is
`crates/wyrd-eval/tests/authority_safety.rs::what_the_grant_covers_is_done_and_nothing_else_is`.
Its oracle reads the operator's flags, not the broker's state, and is asked about every
interaction the world sees, in runs that finish and in runs that are refused.

None of this is a proof. The argument in section 5 is a sketch over code read by hand,
and the tests show the cases tried. A mechanized statement over a formal semantics of
Stratum 0 is what G6 asks for.

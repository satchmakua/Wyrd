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
| one call to a model | `model` | `io.model` |
| read an environment variable | `env` | `env` |
| read the real clock, wait on it (a supervisor's wait before a restart, too) | `now_ms`, `sleep_ms` | `clock` |

Three host methods are not interactions. `fs_locate` computes where a path points *as
written* from its text alone and asks the filesystem nothing
(`crates/wyrd-eval/src/host.rs::locate`). `provenance` and `halted` tell the host what
the next interactions are for and ask whether to stop; a journal uses them. A Wyrd run
never calls `tool` or `cite`, which belong to sessions (section 6).

What a run *returns* and what it prints are its result, handed to whoever ran it. They
are not interactions, and the theorem says nothing about them.

**The grant** `G` is what the operator gave the run (`crates/wyrd-eval/src/lib.rs::RunConfig`):

- filesystem locations, each readable, writable, or both
  (`crates/wyrd-eval/src/grants.rs::FsGrant`);
- no network, named hosts, or every host (`crates/wyrd-eval/src/grants.rs::NetGrant`);
- the models it may call, each by its exact id, and what the operator says of each:
  what it costs, and where its provider's calls go
  (`crates/wyrd-eval/src/grants.rs::Grants`);
- what the operator narrowed a capability to before the program held it: the kinds of
  request a `Net` may make and how many, budgets on a `Model`, and the arguments a
  capability the module declares may be given;
- the environment variables passed through from the host;
- whether the clock is the real one;
- the principal `P0` the run acts as;
- the entry point's effect row `R`, as the checker reports it. `wyrd run` always gives
  the run this row. An embedder that gives none gets no clause 7.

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
   nowhere else, and it is the kind of request — GET, POST, PUT, PATCH, or DELETE —
   that the operation making it names. There is a capability whose root was minted from
   `G`'s network grant, with no capability on its chain revoked, every limit on the
   chain admitting that host and that kind of request, and every metered capability on
   the chain charged one use it still had. A redirect is a new request: this holds for
   each hop separately, for the kind of request the hop is.
4. **Model calls.** If `i` is a call to a model, it asks one model, which `G` grants by
   its exact id, at the endpoint `G` gives for that model's provider and nowhere else,
   and it offers the model no tools. There is a capability whose root was minted from
   `G`'s model grant, with no capability on its chain revoked, every limit on the chain
   naming that model, every metered capability on the chain charged one use it still
   had, and every budget of tokens and of money on the chain no smaller, at that
   moment, than the most the call could take as the interpreter reckons it (L9).
5. **Ambient observations.** If `i` reads an environment variable, `G` passes that
   variable through. If `i` reads or waits on the real clock, `G` says the clock is real.
6. **Principal.** `i` is done as `P0` or a principal derived from `P0`, no principal in
   whose lineage is revoked at that moment.
7. **Row.** If `i` is anything but a resolution, its effect is in `R`. A resolution made
   for an operation that goes on to reach the world is within `R` too. A resolution of
   a granted path, of a directory given to `narrow`, or for an operation a handler
   answers, is bounded by clauses 1 and 6 alone.

A run with nothing granted therefore has no external interactions at all.

## 4. The lemmas

### L1. No ambient authority

*The interpreter reaches the world only through the host, and only from the call
sites below.*

**Why.** The crates a run is made of — `wyrd-eval`, `wyrd-check`, `wyrd-syntax`,
`wyrd-store` — name nothing in the standard library that reaches a file, the network,
the environment, a process, or a clock, and depend on no crate that could. `unsafe` is
forbidden in each of them, so there is no foreign call to reach through. What is left is
the host, and the interpreter calls an interacting method in seven places:

| site | interaction | what precedes it |
|---|---|---|
| `crates/wyrd-eval/src/lib.rs::granted` | resolve a granted path | it is the operator's own grant |
| `crates/wyrd-eval/src/lib.rs::capability_op` | resolve the directory `narrow` names | `crates/wyrd-eval/src/broker.rs::reaches`: the chain admits it as written |
| `crates/wyrd-eval/src/lib.rs::fs_op` | resolve; then read, write, list, or test | `check` as written; the row; `authorize` on the real location |
| `crates/wyrd-eval/src/lib.rs::net_op` | each HTTP request | `check` on the kind of request, then `authorize` on the host, each hop; the row |
| `crates/wyrd-eval/src/lib.rs::model_op` | each call to a model | the one model the chain names; `admit` on every budget of tokens and money; `authorize`; the row |
| `crates/wyrd-eval/src/lib.rs::default_handler` | environment, real clock | the row; the operator named the variable, or made the clock real |
| `crates/wyrd-eval/src/actors.rs::wait_to_restart` | wait on the real clock before an actor's restart | the row (`crates/wyrd-eval/src/lib.rs::within_row`); the operator made the clock real |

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

An actor's handle (M24) is not authority, but it is how code reaches an actor, and an
actor acts with what its behavior holds. It is held to the same rule: it is made in one
place, `crates/wyrd-eval/src/actors.rs::spawn`, has no literal and no JSON form, and
names an actor of its own run only.

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::a_capability_is_made_only_where_the_document_says`
counts the construction sites, and
`crates/wyrd-eval/tests/authority_safety.rs::an_actor_handle_is_made_only_by_spawning_an_actor`
the actor handles'.
`crates/wyrd-eval/tests/world.rs::an_entry_point_that_asks_for_an_ungranted_capability_does_not_run`,
`crates/wyrd-eval/tests/world.rs::a_run_does_not_start_without_the_model_it_asks_for`,
`crates/wyrd-eval/tests/world.rs::root_caps_holds_what_was_granted_and_nothing_else`,
`crates/wyrd-eval/tests/world.rs::a_modules_own_net_is_not_the_preludes`, and
`crates/wyrd-eval/tests/capabilities.rs::a_declared_capability_needs_no_grant_and_is_answered_by_a_handler`.

### L3. Monotone attenuation

*Whatever a capability admits, every capability it was derived from admits. A budget
is charged along the whole chain.*

**Why.** A derivation adds a limit or a budget and nothing else
(`crates/wyrd-eval/src/broker.rs::derive`), and `narrow`, `confine`, `read_only`,
`meter`, `narrow_models`, `meter_spend`, `narrow_methods`, and `narrow_args` are its
only callers. A limit the operator set before the program held the capability is a
derivation like any other, made first
(`crates/wyrd-eval/src/lib.rs::narrowed_by_operator`,
`crates/wyrd-eval/src/lib.rs::declared_root`), so it is on the chain of everything the
program derives. The check walks the
whole chain and refuses at the first limit that does not admit the access
(`crates/wyrd-eval/src/broker.rs::scope_denial`), so the set a capability admits is the
intersection of the limits on its chain, and a longer chain can only intersect further.
The root's limit is the grant (`crates/wyrd-eval/src/broker.rs::grant`). `authorize`
charges every metered capability on the chain and refuses if any is spent
(`crates/wyrd-eval/src/broker.rs::authorize`), so deriving a fresh capability does not
escape a budget above it, and a refused operation spends nothing. A budget of tokens or
of money is held along the chain in the same way: a call is admitted only if every one
above it covers the call (`crates/wyrd-eval/src/broker.rs::admit`), and what the call
used is charged to every one of them (`crates/wyrd-eval/src/broker.rs::charge`).

**Exercised by.**
`crates/wyrd-eval/src/broker.rs::a_derived_capability_admits_nothing_an_ancestor_refuses`
compares 2,000 seeded random derivation trees.
`crates/wyrd-eval/src/broker.rs::a_grant_bounds_everything_derived_from_it`,
`crates/wyrd-eval/src/broker.rs::confining_and_read_only_only_ever_weaken`,
`crates/wyrd-eval/src/broker.rs::a_budget_cannot_be_evaded_by_deriving_a_child`,
`crates/wyrd-eval/src/broker.rs::a_refused_operation_spends_no_budget`,
`crates/wyrd-eval/tests/capabilities.rs::attenuation_is_strictly_weakening`,
`crates/wyrd-eval/tests/world.rs::a_program_can_confine_and_freeze_what_it_hands_on`,
`crates/wyrd-eval/tests/world.rs::every_hop_is_charged_to_the_meter`, and
`crates/wyrd-eval/tests/world.rs::every_budget_on_a_models_chain_is_held_and_charged`.
For limits on what an operation is given,
`crates/wyrd-eval/src/broker.rs::what_a_narrowed_capability_may_be_given_every_ancestor_may`
compares 2,000 more seeded trees of narrowings by method and by argument, beside
`crates/wyrd-eval/src/broker.rs::a_method_limit_admits_only_the_methods_it_names`,
`crates/wyrd-eval/src/broker.rs::narrowing_by_argument_only_ever_shrinks_and_the_operators_names_its_flag`,
`crates/wyrd-eval/tests/capabilities.rs::narrowing_by_argument_can_only_shrink`, and
`crates/wyrd-eval/tests/world.rs::the_operator_can_grant_a_net_for_some_methods_and_so_many_requests`.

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
it leads (`crates/wyrd-eval/src/lib.rs::fs_op`). Whether a location is beneath a
granted one is compared a component at a time, in the host's path syntax
(`crates/wyrd-eval/src/broker.rs::beneath`). Built for anything but Windows, a path
written the Windows way is read by Windows rules (`crates/wyrd-eval/src/winpath.rs::beneath`).
Those rules are held to the standard library's own on Windows
(`crates/wyrd-eval/src/winpath.rs::every_comparison_agrees_with_the_standard_library_on_windows`),
so a run inside the WebAssembly component (M23) is confined as a run here is. The host is
handed the resolved location, not the text. For a request, the URL is parsed strictly, and one that could be
read two ways is an error rather than a request
(`crates/wyrd-eval/src/url.rs::Url`); the host and port authorized are the ones
requested; a program cannot set `Host` or the headers that frame a request; and each
redirect is authorized as a new request before it is made
(`crates/wyrd-eval/src/lib.rs::net_op`). The kind of request is the operation's — `get`
makes a GET — and it is checked against the chain before the host is, on every hop, as
the kind that hop is: a redirect that continues as a GET is refused by a capability
that may only POST. The host is handed that kind, and the real one makes it or makes
nothing.

**Exercised by.**
`crates/wyrd-eval/tests/world.rs::reading_outside_the_grant_is_denied_however_the_path_is_spelled`,
`crates/wyrd-eval/tests/world.rs::a_path_outside_the_grant_as_written_is_refused_without_asking_the_filesystem`,
`crates/wyrd-eval/src/broker.rs::a_path_is_held_to_the_grant_as_written_before_it_is_resolved`,
`crates/wyrd-eval/tests/world.rs::a_redirect_is_followed_only_to_a_granted_host`,
`crates/wyrd-eval/tests/world.rs::a_request_goes_where_its_url_says_and_nowhere_a_header_says`,
`crates/wyrd-eval/tests/world.rs::a_url_that_could_be_read_two_ways_is_an_error_not_a_request`,
`crates/wyrd-eval/tests/world.rs::a_net_narrowed_to_some_methods_refuses_the_rest_before_anything_is_sent`,
`crates/wyrd-eval/tests/world.rs::a_redirect_cannot_turn_a_request_into_a_kind_that_is_not_allowed`,
and, against a real filesystem and a real socket,
`crates/weft-host/tests/http.rs::put_patch_and_delete_are_sent_as_what_they_are`,
`crates/wyrd-cli/tests/narrowing.rs::patch_and_delete_reach_a_server_only_when_they_were_granted`,
`crates/wyrd-cli/tests/authority.rs::reading_outside_the_granted_root_is_denied_directly_through_dotdot_and_through_a_link`,
`crates/wyrd-cli/tests/authority.rs::a_redirect_to_a_host_that_was_not_granted_is_refused`
and, inside the component,
`crates/wyrd-cli/tests/component.rs::what_the_broker_inside_refuses_it_refuses_as_the_broker_here_does`.

### L6. The runtime's hold on the entry row

*No operation reaches the world whose effect is outside the row the run was given.*

**Why.** Statically, a function's row counts everything it performs, calls, or refers
to as a value, and a declared row that is too narrow is rejected
(`crates/wyrd-check/src/lib.rs::check_declared_rows`). The runtime does not rely on
that. Before a capability operation's first interaction it checks the operation's
effect against the row (`crates/wyrd-eval/src/lib.rs::reach`), and before an ambient
operation is answered it does the same
(`crates/wyrd-eval/src/lib.rs::default_handler`). An operation a handler answers
reaches nothing itself; whatever the handler's arm does is checked in its turn. A
supervisor's wait before an actor's restart is the `clock` effect, and is checked against
the row when it happens, whatever made the policy
(`crates/wyrd-eval/src/actors.rs::wait_to_restart`).

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::an_operation_outside_the_entry_row_asks_the_filesystem_nothing`,
`crates/wyrd-eval/tests/actors.rs::a_supervisor_that_waits_is_the_clock_effect_and_its_wait_is_held_to_the_row`,
`crates/wyrd-eval/tests/world.rs::the_entry_row_bounds_capability_operations_too`,
`crates/wyrd-eval/tests/world.rs::the_entry_row_bounds_model_calls_too`, and
`crates/wyrd-eval/tests/language.rs::an_ambient_effect_outside_the_entry_row_stops_the_run`.

### L7. Principals only narrow

*Code acts as the principal the run was given or one derived from it, and a revoked
principal, or one derived from it, does nothing.*

**Why.** The run starts as `P0`. The acting principal changes only in an `as` block,
which requires its target to be the acting principal or derived from it, with no
revoked principal in its lineage (`crates/wyrd-eval/src/lib.rs::eval_as`), and restores
the previous one when the block ends. It changes too while an actor's behavior runs, to
the principal that was acting where the actor was spawned, and is restored when the
delivery ends (`crates/wyrd-eval/src/actors.rs::deliver`). So by induction the acting
principal is always `P0` or derived from it. A principal is derived only by extending a chain
(`crates/wyrd-store/src/principal.rs::derive`), and a program cannot make one from
text. Only code acting as an ancestor can revoke a principal
(`crates/wyrd-eval/src/lib.rs::principal_op`). And before every interaction the
interpreter names the acting principal to the host, refusing first if any principal in
its lineage has been revoked (`crates/wyrd-eval/src/lib.rs::tell`).

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::an_interaction_is_done_as_the_runs_principal_or_one_derived_from_it`,
`crates/wyrd-eval/tests/authority_safety.rs::a_model_call_goes_where_the_operator_said_as_whoever_is_acting`,
`crates/wyrd-eval/tests/principals.rs::a_principal_acts_as_itself_or_one_derived_from_it_and_never_wider`,
`crates/wyrd-eval/tests/principals.rs::only_an_ancestor_revokes_and_revoking_takes_the_subtree`,
`crates/wyrd-eval/tests/principals.rs::every_interaction_is_told_who_it_is_done_as`,
`crates/wyrd-eval/tests/actors.rs::an_actor_acts_as_the_principal_that_spawned_it_with_its_name_on_what_it_does`,
and
`crates/wyrd-eval/tests/actors.rs::an_actor_whose_spawner_was_revoked_does_nothing_and_is_not_restarted`.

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

### L9. A model call is bounded before it is made, and what it answers is data

*A call reaches the one model its chain names, at the operator's endpoint, and only if
every budget above it covers the most the call could take. Nothing a model answers is
authority.*

**Why.** *Which model.* A call takes no model as an argument. The broker gives the
models every limit on the capability's chain names
(`crates/wyrd-eval/src/broker.rs::model_for`): if that is one model, the call goes to
it; if it is several, the call is refused, because the broker does not choose; if it is
none, the limit that excludes what the program narrowed to refuses it. A model is named
by the whole text of its id, so by L3 the one called is one the grant names exactly.
*Where.* The endpoint is the one the grant gives for the model's provider
(`crates/wyrd-eval/src/grants.rs::model_endpoint`): the provider's own, unless the
operator named another. No value of the program's reaches it.
*How much.* Before a call, the interpreter reckons the most it could take
(`crates/wyrd-eval/src/lib.rs::model_op`): a token for every byte it sends,
`crates/wyrd-eval/src/lib.rs::MODEL_FRAMING_TOKENS` more for what frames a prompt, and
all of the output the call allows; and in money, that at the operator's price for the
model. `admit` refuses the call unless every budget of tokens and of money on the chain
has that much left, and refuses outright a budget of money on a model the operator gave
no price for. After the call, `charge` takes what the service says it used from every
budget on the chain, never below zero. So as long as the service's count for a call is
no more than the reckoning (section 6), no budget is passed: each call leaves every
budget above it at zero or more, and the calls charged to a budget sum to no more than
it was given.
*What comes back.* The host returns a text and three numbers
(`crates/wyrd-eval/src/host.rs::ModelAnswer`). `complete` hands the program the text.
`extract` reads it against the shape the program named and keeps exactly those fields,
each of the type named (`crates/wyrd-eval/src/extract.rs::read`), building text,
numbers, booleans, lists, maps, and options and nothing else. By L2 none of those is a
capability or can become one. And the request offers no tools
(`crates/weft-host/src/model.rs::messages_request`), so the service is given nothing it
could ask the run to do.

**Exercised by.**
`crates/wyrd-eval/src/broker.rs::a_model_call_is_within_every_limit_and_budget_above_it`
makes calls at random in 2,000 seeded trees of narrowings and budgets, keeping its own
account beside the broker's.
`crates/wyrd-eval/src/broker.rs::a_call_goes_to_the_one_model_every_limit_names`,
`crates/wyrd-eval/src/broker.rs::a_budget_of_tokens_or_money_admits_only_what_it_covers`,
`crates/wyrd-eval/tests/world.rs::a_model_that_was_not_granted_is_refused_before_anything_is_asked`,
`crates/wyrd-eval/tests/world.rs::with_several_models_granted_the_program_says_which`,
`crates/wyrd-eval/tests/world.rs::a_budget_of_tokens_refuses_the_call_that_could_pass_it`,
`crates/wyrd-eval/tests/world.rs::a_budget_of_money_refuses_the_call_that_could_pass_it`,
`crates/wyrd-eval/tests/world.rs::a_budget_of_money_needs_a_price_the_operator_gave`,
`crates/wyrd-eval/tests/world.rs::a_model_is_asked_what_the_program_wrote_where_the_operator_said`,
and
`crates/wyrd-eval/tests/world.rs::what_a_model_extracts_is_data_of_the_shape_the_program_named`.
`crates/wyrd-eval/tests/authority_safety.rs::a_capability_is_made_only_where_the_document_says`
checks that the code reading an answer constructs no authority. Through the built
binary, against a stand-in service on a real socket:
`crates/wyrd-cli/tests/model.rs::a_model_that_was_not_granted_is_refused_and_asked_nothing`,
`crates/wyrd-cli/tests/model.rs::a_call_that_could_pass_its_budget_of_tokens_is_refused_before_it_is_made`,
`crates/wyrd-cli/tests/model.rs::a_call_that_could_pass_its_budget_of_money_is_refused_before_it_is_made`,
and
`crates/wyrd-cli/tests/model.rs::a_program_asks_the_model_it_was_granted_and_holds_what_it_says_to_a_shape`.

### L10. An argument is judged as the operation receives it

*An operation of a capability the module declares reaches its handler only if every
limit over arguments on the capability's chain admits what the operation was given,
compared exactly; and what is compared is what the handler's arm receives.*

**Why.** Before a declared operation is authorized, and before any handler is asked,
the interpreter pairs each parameter the operation declares with the value given in
that parameter's place and has the broker check them
(`crates/wyrd-eval/src/lib.rs::declared_op`). A limit over arguments names parameters,
each with the values it may be given. For every parameter a limit names, the operation
has to take that parameter, or it is refused, since nothing could hold it to the limit;
and the value has to be one of the limit's, or it is refused
(`crates/wyrd-eval/src/broker.rs::args_denial`). Equality is on text, whole numbers,
and `Bool`s, each as what it is (`crates/wyrd-eval/src/broker.rs::Exact`): no value is
folded, trimmed, resolved, or converted, so no other spelling of a value equals it, and
a value of any other kind equals nothing. A handler's arm binds its arguments by
position. On a capability with any limit over arguments, an argument named for one
parameter and put in another's place is refused, so the value the broker judges under
a parameter's name is the value the arm receives in that parameter's place. By L3 the
limits on a chain intersect, so narrowing by argument again can only shrink what is
admitted.

The operator's `<Capability>.<parameter>=<value>` is the same limit, derived when the
capability is minted for the entry point, with the value read as the parameter's
declared type (`crates/wyrd-eval/src/lib.rs::declared_root`). So is
`<Capability>.uses=<n>`, a meter derived on top of it (M18): every operation charges it
through the chain, as every budget is charged (L3). A flag naming a capability the entry
point does not take, or a parameter none of its operations has, stops the run before it
starts, so a limit the operator asked for is never one that nothing is held to.

What this adds to the theorem is about what a handler is asked, not about what it may
do. An arm makes its interactions with capabilities it holds itself (L2), and every
clause holds for those whatever its arguments were.

**Exercised by.**
`crates/wyrd-eval/src/broker.rs::an_argument_limit_admits_only_the_values_it_names_exactly`,
`crates/wyrd-eval/tests/capabilities.rs::a_capability_narrowed_to_one_repository_is_refused_on_any_other_however_it_is_spelled`,
`crates/wyrd-eval/tests/capabilities.rs::what_is_judged_by_name_is_what_the_operation_receives`,
`crates/wyrd-eval/tests/capabilities.rs::an_operation_that_cannot_be_held_to_the_narrowing_is_refused`,
`crates/wyrd-eval/tests/capabilities.rs::numbers_and_bools_are_narrowed_exactly_and_nothing_else_can_be`,
`crates/wyrd-eval/tests/capabilities.rs::the_operator_can_hand_over_a_capability_already_narrowed`,
`crates/wyrd-eval/tests/capabilities.rs::a_grant_that_narrows_nothing_stops_the_run_before_it_starts`,
and, through the built binary against a server on a real socket,
`crates/wyrd-cli/tests/narrowing.rs::a_capability_narrowed_to_one_repository_is_refused_on_any_other_however_it_is_spelled`.

### L11. What is executed is what was previewed

*Call an interaction an act if it writes a file or makes a request that is not a GET.
In a preview, no act is asked of the world. In an execution of a preview, the acts
asked of the world are a prefix, in order, of the acts the preview recorded.*

**Why.** Both are hosts placed between the interpreter and the host that reaches the
world, so every clause of the theorem holds of what passes through them: an act an
execution performs was authorized by the broker, under the grants in the preview's
header, as in any run. The previewing host passes observations on and records each act
as asked for without calling the host beneath it
(`crates/weft-journal/src/preview.rs::Preview`). The executing host answers every
observation from the preview's journal and calls the host beneath it for an act only
when that act is the next interaction the journal recorded — the same operation, the
same arguments with payloads compared by hash, for the same program operation under
the same authority and principal (`crates/weft-journal/src/replay.rs::expect`,
`crates/weft-journal/src/execute.rs::Execute`). The first call that is not the next one
recorded matches nothing, is not passed on, and stops the run; no call after it
matches either. What an act really answers is not compared: a program that then does
something else is stopped at its next interaction. An execution is refused outright
for a journal that is not a preview, whose previewed run did not finish, or whose chain
does not hold.

**Exercised by.**
`crates/weft-journal/tests/journal.rs::a_preview_observes_for_real_and_records_its_acts_without_performing_them`,
`crates/weft-journal/tests/journal.rs::an_execution_does_exactly_the_acts_previewed_from_what_the_preview_saw`,
`crates/weft-journal/tests/journal.rs::an_edited_program_is_stopped_before_its_first_act_that_was_not_previewed`,
`crates/weft-journal/tests/journal.rs::an_act_that_fails_ends_the_run_short_of_its_preview`,
`crates/weft-journal/tests/journal.rs::only_a_preview_that_finished_can_be_executed`,
and, through the built binary against a server on a real socket,
`crates/wyrd-cli/tests/preview.rs::a_preview_says_what_a_run_would_do_and_does_none_of_it`,
`crates/wyrd-cli/tests/preview.rs::an_execution_does_exactly_what_was_previewed_after_the_world_has_changed`,
`crates/wyrd-cli/tests/preview.rs::an_edited_program_is_stopped_before_its_first_act_that_was_not_previewed`,
`crates/wyrd-cli/tests/preview.rs::a_journal_that_no_longer_matches_or_is_not_a_preview_is_not_executed`,
and
`crates/wyrd-cli/tests/preview.rs::nothing_is_written_during_a_preview_and_the_key_is_the_hosts_at_execution`.

### L12. Actors add no authority, and a supervisor retries no refusal

*Whatever an actor does, the code that spawned it could have done, as the principal
acting where it was spawned. A refusal ends the run, whatever the actor's supervisor
says.*

**Why.** An actor (M24, [ADR-0025](adr/0025-actors-and-supervision.md)) is a behavior,
a function value the program held, and a state, a value it held. Delivering a message
calls the behavior with the state and the message (`crates/wyrd-eval/src/actors.rs::deliver`).
So every interaction an actor makes is made by the program's own code, from the sites in
L1, with capabilities it held, and L2–L7 apply to it unchanged. The scheduler mints no
capability and no principal: `actors.rs` is among the files
`crates/wyrd-eval/tests/authority_safety.rs::a_capability_is_made_only_where_the_document_says`
holds to that. A delivery acts as the principal that spawned the actor (L7). A supervisor
answers only the behavior's own failures (`crates/wyrd-eval/src/actors.rs::supervised`):
a refusal by the broker or for a principal, an ungranted capability, an effect outside
the row, the run's limits, and a stop by the host end the run. So supervision is no way
to try a refused operation again. A restart undoes nothing, and no clause depends on
undoing: an interaction made before a failure was made under the checks above.

**Exercised by.**
`crates/wyrd-eval/tests/authority_safety.rs::what_the_grant_covers_is_done_and_nothing_else_is`
(six programs whose actors reach for files, given a capability by closing over it or in
a message, under supervisors that restart),
`crates/wyrd-eval/tests/actors.rs::what_the_run_itself_refuses_ends_the_run_whatever_the_supervisor_says`,
and
`crates/wyrd-eval/tests/actors.rs::an_actor_whose_spawner_was_revoked_does_nothing_and_is_not_restarted`.

## 5. The theorem from the lemmas

Take an interaction `i`. By L1 it was made from one of seven sites. One made while an
actor's behavior runs is no different: it was made by the program's code, from one of
the same sites (L12).

- *From `granted`*: `i` resolves a path the operator granted. Clause 1.
- *From `capability_op`*: `i` resolves the directory a `narrow` names, after the chain
  was found to admit it as written. By L2 the chain's root was minted from `G`, and by
  L3 what the chain admits the root admits. Clause 1.
- *From `fs_op`*: the path was admitted as written before anything else, which gives
  clause 1 for the resolution as above. The read, write, list, or test follows
  `authorize` on the real location: no capability on the chain is revoked (L4), and
  every limit admits the location (L5), the root's among them (L3), and the root is
  `G`'s (L2). Clause 2. The row was checked before the resolution, unless a handler
  answers the operation, in which case the operation reaches nothing more. Clause 7.
- *From `net_op`*: each request follows a check of the kind of request it is and
  `authorize` on the host and port in its URL, which is where the request goes and the
  kind it is made as (L5); the rest as for files, with every metered capability charged
  (L3). Clause 3. The row is checked before each request. Clause 7.
- *From `model_op`*: the call follows the broker's answer to which model, its
  admission of the call against every budget, and `authorize`. The model is the one
  every limit on the chain names (L9), the root's among them (L3), and the root is
  `G`'s (L2); no capability on the chain is revoked (L4); every metered capability was
  charged a use, and every budget of tokens and of money covered the reckoning (L3,
  L9); the endpoint is `G`'s, and the request offers no tools (L9). Clause 4. The row
  is checked before the call, unless a handler answers in the model's place, in which
  case nothing is asked. Clause 7.
- *From `default_handler`*: the row is checked first (L6), and the host is asked only
  for a variable the operator passed through, or for the clock the operator made real.
  Clauses 5 and 7.
- *From `wait_to_restart`*: the row is checked first (L6), and the host's clock is
  waited on only when the operator made it real. Clauses 5 and 7.

In every case the interpreter named the acting principal to the host just before, and
that principal is `P0` or derived from it, with no revoked principal in its lineage
(L7). Clause 6. And the program that ran had no grant context in it (L8), so no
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
  A model call is one request to the endpoint the call names, carrying the prompt and
  no tools, with the key for that endpoint attached by the host and never held by the
  program
  (`crates/weft-host/tests/model.rs::a_call_is_one_request_carrying_the_prompt_the_credential_and_no_tools`),
  and a redirect is not followed, so a prompt goes nowhere the operator did not name
  (`crates/weft-host/tests/model.rs::a_redirect_is_not_followed_so_a_prompt_goes_only_where_the_operator_said`).
- **The model service counts as L9 takes it to.** No more input tokens than the bytes
  it was sent plus the allowance for framing, and an answer no longer than the limit
  the call gave. Both are properties of a service outside this codebase. Against a
  stand-in they hold by construction, and they have not been measured against a real
  one. What a budget is charged is the service's own count, and money is that count at
  the price the operator stated: an account of the run, not the provider's bill. A call
  that fails or times out is charged a use and no tokens, whatever the service made of
  it.
- **Inside the WebAssembly component (M23), the outside is the host.** A run made
  inside `weft-component` is the same interpreter, broker, and recorder, and its world
  is what the component imports: exactly the `Host` trait's calls and the journal's sink
  and clock
  (`crates/weft-wasmtime/tests/component.rs::the_component_imports_the_world_a_run_reaches_and_nothing_else`).
  The crates it is built from name nothing that reaches the world but the `Write` a
  journal is written to
  (`crates/wyrd-eval/tests/authority_safety.rs::the_component_is_built_from_crates_that_reach_nothing_but_its_imports`).
  Wasmtime and `weft-wasmtime` are assumed as the host is: trusted to keep the
  component's memory its own and to do what each import asks, and no more.
- **Nothing else moves the filesystem under the run.** A path is resolved, authorized,
  and then used. The program has no operation that makes a link or moves a directory,
  so it cannot change where a path leads in between. Another process could, and that
  race is not defended against.
- **No foreign code.** There is no FFI, and `unsafe` is forbidden in every crate a run
  is made of. One crate allows it, in two functions: `wyrd-native` (M19,
  [ADR-0018](adr/0018-native-code-for-the-integer-core.md)) calls compiled code
  (`crates/wyrd-native/src/lib.rs::call`), and its runtime reads the frame that code
  passes it, to find the call's heap (`crates/wyrd-native/src/general.rs::parts`). That
  code performs no effects and touches only a frame of its own and, for a function over
  values beyond numbers (M20.5, [ADR-0020](adr/0020-values-in-compiled-code.md)), a heap
  of the interpreter's own values, on which it does only the interpreter's pure
  operations (`crates/wyrd-eval/src/pure.rs`). It can hold a capability or a principal,
  since a pure function may pass one along, but it answers no call on one: each is handed
  back, and the interpreter makes it as this document describes
  (`crates/wyrd-native/src/general.rs::answers`). Its sources are held to what the
  interpreter's are: nothing that reaches the world, and no capability or principal made
  (`crates/wyrd-eval/tests/authority_safety.rs::compiled_code_has_no_way_to_the_world_and_makes_no_authority`).
  So it reaches nothing this theorem governs. A tiered run (M20,
  [ADR-0019](adr/0019-tiered-runs.md)) is still the interpreter's: it calls that code for
  the functions that compiled, and every interaction it makes is made as this document
  describes, so the theorem holds for it as stated. What compiled code does not do itself
  — an effect, an operation on a capability or a principal — it asks the run for (M20.6,
  [ADR-0021](adr/0021-compiled-code-asks-the-run.md)): the interpreter evaluates that
  expression of the module, as it would have, with the scope and the call chain compiled
  code is in, so each such interaction is the interpreter's too, made through the broker
  in the order of checks above. Compiled code that performs effects itself would need the
  statement extended; there is none. The WebAssembly component (M23,
  [ADR-0024](adr/0024-the-webassembly-component-target.md)) denies `unsafe`, and allows
  it only in the module holding the bindings wit-bindgen generates for its imports and
  its export: the canonical ABI's glue, which is wit-bindgen's.
- **One thread.** The interpreter evaluates one thing at a time, so "at that moment" in
  the theorem is well defined.
- **The implementation language.** Rust's memory safety, and the compiler.

**Not said.**

- **Where data goes within the authority granted.** A program allowed to read a private
  file and to post to a host may post the file. There is no noninterference claim, here
  or anywhere; data labels are Phase 4, and advisory when they come.
- **That a grant was wise.** The theorem bounds a run by its grant. Whether to give the
  grant is the operator's decision.
- **What a model is told, and whether what it says is so.** A prompt can carry anything
  the program can read, so a granted model is a way out for data, as a granted host is.
  An answer is held to a shape when the program asks for one, and to nothing more: a
  model that was told to lie, by the text it was given to read, can still change what a
  program that trusts its answer does with the authority the program already holds.
  What it cannot do is reach anything itself.
- **That a model is called only this way.** A program granted a provider's host as a
  `Net` can still send it a request it wrote itself; that is a request, held to clause
  3 and to nothing in clause 4. An operator who wants model calls metered grants the
  model and not the host.
- **What a handler does with what it is given.** L10 bounds what an arm is asked. An arm
  that ignores its `repo` and acts on another repository is bounded by the
  capabilities the arm itself holds, and by nothing in the narrowing. A capability
  narrowed by argument is as good as the code that implements it.
- **What a previewed act will answer.** A preview takes each act to succeed, and a
  program that reads an act's answer is previewed as though there were nothing in it.
  L11 bounds what an execution does by what was previewed; it does not say the preview
  showed everything the program would go on to do. A GET is taken to observe, and is
  made during a preview whatever it does at the other end.
- **Whose arm it is.** A handler's arm runs as the principal that performed the
  operation. That principal is still `P0` or derived from it, so clause 6 holds, but an
  arm written by one principal can run as another.
- **Resources.** Steps and call depth are bounded and a run that exceeds them stops.
  Memory is not bounded.
- **The record.** A journal of the interactions is tamper-evident and not signed.
- **Processes.** A process using Weft through `wyrd session` or the Python SDK gets the
  same broker, limits, and order of checks for the calls it makes through the session
  (`crates/libweft/src/lib.rs::Session`). What the process does on its own is outside
  any of this: that guarantee is at process granularity, and this theorem is not. A
  session brokers no model calls, and refuses a grant of one rather than accept a limit
  it could not hold anything to
  (`crates/libweft/tests/session.rs::a_session_refuses_a_grant_it_could_not_hold_anything_to`).
  It holds the kinds of request the operator granted, and refuses a narrowing by
  argument, having no declared capability to narrow
  (`crates/libweft/tests/session.rs::a_session_holds_the_kinds_of_request_the_operator_granted`).
  A citation of evidence (M31.6) is a read: it is checked as written and as it resolves,
  in the order a read is, before the host opens the file, and a citation the grant does
  not cover is refused with the same denial a read gets
  (`crates/libweft/tests/session.rs::a_citation_is_held_as_a_read_is`).
- **Compiled code.** This is the interpreter's theorem. Code generation is Phase 2, and
  will have to earn it again.

## 7. The evidence, graded

| lemma | by construction | property-tested | by example |
|---|---|---|---|
| L1 no ambient authority | the crates' sources and dependencies, scanned by a test | — | a run with nothing granted; the ambient observations |
| L2 unforgeability | four construction sites, counted by a test | — | ungranted entry points; `RootCaps`; a module's own `Net` |
| L3 monotone attenuation | — | 2,000 seeded derivation trees; 2,000 more of narrowings by method and by argument | narrowing, confining, read-only, budgets of uses, tokens, and money, the operator's limits |
| L4 total revocation | — | 2,000 seeded derivation trees | a revoked capability and its children |
| L5 written and real | — | — | `..`, links, absolute paths, redirects, headers, ambiguous URLs, the kind of request on every hop; a real filesystem and socket |
| L6 the entry row | — | — | a capability operation and an ambient one outside the row |
| L7 principals narrow | — | — | acting wider, a sibling, a revoked lineage, revoked mid-block |
| L8 grant contexts | elaborated away before the run | — | filling, shadowing, the `as` boundary |
| L9 model calls | one site makes the call; the code that reads an answer constructs no authority, checked by a test; a request has no field for tools | 2,000 seeded trees of narrowings and budgets, with calls at random | an ungranted model, a near-miss id, two models, budgets of tokens, money, and uses, a model with no price, an answer of another shape; a stand-in service on a real socket |
| L10 arguments as received | one site performs a declared operation, after the check | covered by L3's trees of narrowings by argument | other spellings of a value, other kinds of value, an argument out of its place, an operation without the parameter, the operator's narrowing; a server on a real socket |
| L11 executed as previewed | two hosts between the interpreter and the world: one never passes an act on, the other passes one on only after it has matched the record | — | a changed world, an edited program at its first, second, and extra act, a failing act, an edited preview, a recording offered as a preview; a server on a real socket |
| L12 actors | the scheduler mints nothing, checked by a test; one place makes an actor's handle, checked by a test | — | a read through a closed-over capability or one sent in a message; paths outside the grant under a supervisor that restarts; a read-only copy; a revoked capability; a revoked spawner; the run's limits and the row inside a behavior |
| the theorem | — | — | 51 programs that try to reach past a grant, each interaction judged by an oracle written against the grant |

The last row is
`crates/wyrd-eval/tests/authority_safety.rs::what_the_grant_covers_is_done_and_nothing_else_is`.
Its oracle reads the operator's flags, not the broker's state, and is asked about every
interaction the world sees, in runs that finish and in runs that are refused.

None of this is a proof. The argument in section 5 is a sketch over code read by hand,
and the tests show the cases tried. A mechanized statement over a formal semantics of
Stratum 0 is what G6 asks for.

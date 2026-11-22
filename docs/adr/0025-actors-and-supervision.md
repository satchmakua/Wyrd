# 25. Actors and supervision

- **Status:** Accepted
- **Date:** 2026-11-22

## Context

The foundational design gives agents "the Erlang answer" (§13.6): an actor is a mailbox,
a state, an effect-typed behavior, its grants, and a supervision policy, and supervisors
restart, back off, and escalate. It is the second item of the roadmap's "Later in
Phase 2". ADR-0022 scoped Weft to one machine, with no distribution, no fiber mode, and
no `weftd` until something needs them.

Three rules shape what an actor can be here:

- **The four-stratum rule (§8.1).** An actor must be a runtime service over what the
  kernel already has, not a new primitive.
- **Determinism (§13.2).** A run is recorded once and re-derived on replay. A scheduler
  that interleaves by the clock or by threads would add a source of difference that the
  journal does not hold.
- **A denial is not a value a program can catch (§9.7).** Until now, no runtime failure
  could be caught at all: `EvalError` is "the stand-in for the `abort` effect, which
  terminates the task and surfaces to supervision (§13.6)". Supervision is the first
  thing that answers a failure, so it has to say which failures it answers.

## Decision

**An actor is a closure, a value, and a place in one queue, run by a scheduler that is
Weft's default handler for one new effect, `spawn`. Messages are delivered one at a
time, in the order they were sent, on the run's own thread. A supervisor answers the
behavior's own failures. It never answers what the run itself refused.**

- **Five operations and three policies**, as prelude data (`crates/wyrd-check/src/prelude.rs`):
  - `Actor.spawn(name, behavior, initial, policy) -> Actor` makes an actor. Its behavior
    is a function value called as `(state, message) -> state`, and its result is the
    actor's state from then on.
  - `Actor.send(actor, message)` puts a message in the queue.
  - `Actor.run() -> Int` delivers every message waiting, and every message those
    deliveries send, until none is left. It gives back how many were delivered.
  - `Actor.state(actor)` and `Actor.status(actor)` read an actor: its state, and
    `running`, `stopped`, or `failed`.
  - All five perform `spawn`. The checker charges them as it charges any effect, the
    entry point's row bounds them, and a handler can answer them, to mock or to trace.
    Weft's default handler is the scheduler (`crates/wyrd-eval/src/actors.rs`).
  - A policy is a value. `Supervisor.restart(limit)`, `Supervisor.stop()`, and
    `Supervisor.escalate()` are pure functions. `Supervisor.backoff(limit, first_ms)`
    makes a supervisor that waits before each restart. A wait is on the run's clock, so
    making one is the `clock` effect, as `clock.sleep` is, and the row of whatever makes
    one says so.
- **One queue for the whole run.** A message sent while another is being delivered goes
  to the back of the queue, whichever actor it is for. Only the run's own code drives
  the scheduler. `Actor.run` called from a behavior fails, and a behavior sends messages
  instead, so deliveries never nest.
- **Supervision.** A failure in a behavior goes to its actor's supervisor:
  - **Restart** gives the actor its first state again and drops the message it failed
    on. Past its limit, counted over the actor's life, a restart policy escalates.
  - **Backoff** restarts the same way, after a wait: the policy's first wait before the
    first restart, and twice as long before each one after, never longer than one
    `clock.sleep` may wait. On the run's own clock the wait moves the clock. Under
    `--real-clock` it is the host's, recorded as a wait for `Supervisor.restart`. The
    wait is held to the entry point's row when it happens, as any effect is, whatever
    made the policy.
  - **Stop** marks the actor stopped. It keeps the last state it had. Messages sent to
    it afterwards, or waiting for it, are not delivered, and are counted.
  - **Escalate** marks the actor failed, and passes the failure to the nearest running
    actor above it: the one whose behavior spawned it. That actor's supervisor answers
    it as that actor's own failure. From the top, the failure ends the run with
    **`W3010`**. Its message names every actor it passed through, and its span and
    repair are the original failure's, so the edit offered is the one that fixes it.
  - **Not answered by a supervisor:** the run's limits (`W3009`), a refusal by the broker
    or for a principal, an ungranted capability, an effect outside the row, and a stop by
    the host (a replay that diverged, a journal that cannot be written). They end the
    run as they do without actors, so a refusal is never retried.
  - A restart does not undo what the failed delivery did. An interaction it completed
    is done, and it is on the record.
- **Authority.** Spawning grants nothing.
  - A behavior reaches what it closed over and what its messages carry, through the
    broker like any other code. A capability sent in a message is delegated as an
    argument is.
  - An actor acts as the principal acting where it was spawned, not where the message
    was sent or where `Actor.run` was called. An actor spawned in `as bot { … }` acts as
    `bot`. One whose spawner was revoked can do nothing.
  - An actor's handle (`Value::Actor`) is made in one place, `Actor.spawn`. Like a
    capability's handle, it points into state the program cannot reach: the scheduler,
    as the broker for a capability. A program cannot make one from text, and none
    leaves its run (`wyrd.run` gives back text).
- **Handlers.** A behavior is answered by its own handlers and by Weft's, not by
  handlers installed around the code that called `Actor.run`. It is not running inside
  that code, and an arm that does not resume would otherwise unwind through the
  scheduler partway through a delivery.
- **Names.** An actor's name says which one acted, so no two in a run share one. A name
  already taken is given a number: `worker#2`. `Provenance` gains `actor`, left out
  when empty, so a recording without actors is byte for byte what it was. Replay holds
  each interaction to the actor that made it, and `journal show` and `wyrd why` name it.
- **Reports.** `wyrd run` adds `actors: 4 spawned, 10 messages delivered, 1 failed, 1
  restarted` and `actors` in `wyrd.run.v0`, only for a run that spawned an actor. The
  change to the schema is additive. `Run.actors` and `Outcome`'s `actors` carry the
  counts, so a run made inside the component reports them too.

## Alternatives considered

- **Threads, or fibers (§9.6).** Either gives parallelism, and either interleaves in an
  order the journal would have to record before a run could be replayed or resumed.
  ADR-0022 leaves fiber mode until something needs it. One queue gives the isolation
  and supervision of the actor model without concurrency. Concurrency is what fiber
  mode would add later.
- **An actor primitive in the kernel.** §8.1 forbids it, and nothing here needs one: an
  actor is a closure, a value, and a queue.
- **A mailbox for each actor, served in turn.** That order is just as deterministic, but
  harder to state. "In the order sent" is the rule a reader can predict.
- **Delivering the failed message again after a restart.** A message that always fails
  would loop until the step budget ran out. Erlang drops it too.
- **Supervising refusals.** A supervisor that restarted an actor after a denial would
  turn the refusal into a retry, which §9.7 rules out, and a probe could retry forever.
- **Refusing a second actor of the same name.** That adds a way for a run to fail. A
  behavior that spawns its child again after its own restart would fail on the name.
  Numbering keeps names unique without it.
- **Grants at spawn**, as the sketch in §13.6 writes them (`grants = { net: api }`). A
  behavior already holds exactly what it closed over. A map of grants would be a second
  way to pass authority, with nothing new to check. Passing capabilities in the first
  state or in messages is the same discipline.
- **Letting handlers around `Actor.run` answer behaviors.** Dynamic scope would let an
  aborting arm unwind through the scheduler between a delivery's start and its end.
- **A wait as part of `spawn`.** A supervisor's wait reaches the host's clock under
  `--real-clock`. Counted under `spawn`, a run whose row says nothing of `clock` would
  wait on it, and the row would no longer bound what the run did (clause 7 of
  `docs/authority-safety.md`).

## Consequences

- **Shown** (`crates/wyrd-eval/tests/actors.rs`, `crates/wyrd-cli/tests/actors.rs`):
  - Messages arrive in the order sent, one queue for the run, and state carries.
  - A restarted actor starts again from its first state and goes on. Three restarts
    waiting 100, 200, and 400 ms leave the run's clock at 700. Making a backoff is
    charged `clock`, and a policy made some other way waits only within the row.
  - Past its limit, an actor's failure ends the run with `W3010`, which names it, at the
    span inside the behavior, with the repair the same mistake gets outside an actor. A
    child's escalation restarts its parent. A stopped actor keeps its last state.
  - The step budget and the row end the run whatever the supervisor says, and so does a
    revoked spawner.
  - Six programs join the authority-safety corpus: the oracle holds every interaction
    an actor makes to the grant. A path outside the grant, under a supervisor that
    restarts, is refused once and never tried again.
  - `examples/actors.wy` records, shows each actor's interactions, and replays as the
    same run. Replayed against the same program with an actor renamed, it parts from the
    record at that actor's first interaction.
  - A durable run with actors, cut after every record and partway through every line,
    resumes to the same end and the same interactions. Killed mid-run on the host's
    clock, it does too.
  - Inside the component, the example records the journal a run here records. Run
    tiered, it replays interpreted, and the other way round.
- **What it is not:**
  - One thread, and no parallelism.
  - No timeout or budget for one actor: the step budget is the run's, and an actor's
    limits are the capabilities it holds.
  - No selective receive, links, or monitors beyond the spawn tree. No restart
    strategies across siblings. Restarting an actor leaves the actors it spawned as they
    are.
  - Restarts are counted over an actor's life, not within a window of time. The message
    a behavior failed on is dropped, and an undelivered message is only counted.
  - To the checker, `Actor` and `Supervisor` are unknown types. A behavior's arity and a
    policy's kind are checked when the actor is spawned. A mistake there is a `W3000`,
    which carries no repair, as other run-time errors whose edit the runtime cannot name
    do not (ADR-0009).
  - A durable run with actors resumes by running again from its start, as every durable
    run does.
  - Sessions and the Python SDK have no actors. An actor handle does not cross a run or
    a process, and distribution is an adapter (§15.1).

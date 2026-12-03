//! Actors and supervision (§13.6, M24): a runtime service over what the interpreter
//! already has, not a primitive of the language. An actor is a mailbox, a state, a
//! behavior — a function value, called as `(state, message) -> state` — and a
//! supervision policy. The run's scheduler delivers messages one at a time, in the order
//! they were sent, on the run's own thread, so a run with actors is as deterministic as
//! one without: it records, replays, and resumes like any other (§13.2).
//!
//! An actor holds no authority of its own. Its behavior reaches what it closed over and
//! what its messages carry, through the broker like any other code, as the principal that
//! spawned it, and within the entry point's row (§9.4). Spawning grants nothing.
//!
//! A behavior that fails is answered by its supervisor: restart it from its first state,
//! stop it, or escalate — to the actor that spawned it, and from the top to the run.
//! What a supervisor answers is the behavior's own failure. The run's limits, a refusal
//! by the broker or for a principal, an effect outside the row, and a stop by the host
//! end the run as they would without actors: a denial is never retried.

use std::collections::VecDeque;
use std::sync::Arc;

use wyrd_syntax::Span;

use crate::MAX_SLEEP_MS;
use crate::{fail, other, EvalError, Flow, Flowing, Interpreter, Principal, RuntimeError, Value};

/// The enum name a supervision policy carries: `Supervisor.Restart(3, 100)`.
pub const SUPERVISOR: &str = "Supervisor";

/// What a run's actors did, for its report. A run that spawned none says nothing of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActorStats {
    /// Actors spawned.
    pub spawned: u64,
    /// Messages a behavior was called with.
    pub delivered: u64,
    /// Deliveries whose behavior failed.
    pub failed: u64,
    /// Restarts made by supervisors: of an actor that failed, or of one that a failure
    /// was escalated to.
    pub restarted: u64,
    /// Actors their supervisors stopped.
    pub stopped: u64,
    /// Failures passed to the actor that spawned the one that failed.
    pub escalated: u64,
    /// Messages for an actor no longer running: sent after it stopped or failed, or
    /// waiting for it when it did.
    pub undelivered: u64,
}

impl ActorStats {
    /// Whether the run spawned any actor.
    #[must_use]
    pub fn any(&self) -> bool {
        self.spawned > 0
    }
}

/// How a supervisor answers its actor's failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    /// Back to the first state, at most `limit` times over the actor's life, waiting
    /// `backoff_ms` on the run's clock before the first restart and twice as long before
    /// each one after; past the limit, escalate.
    Restart { limit: u64, backoff_ms: i64 },
    /// Stop the actor: what is sent to it afterwards is not delivered.
    Stop,
    /// Pass the failure to the actor that spawned this one, or from the top to the run.
    Escalate,
}

/// The policy a `Supervisor.*` value stands for.
fn policy_of(value: &Value) -> Option<Policy> {
    let Value::Variant {
        owner,
        name,
        payload,
    } = value
    else {
        return None;
    };
    if &**owner != SUPERVISOR {
        return None;
    }
    match (&**name, payload.as_slice()) {
        ("Restart", [limit, backoff]) => Some(Policy::Restart {
            limit: u64::try_from(limit.as_int()?).ok()?,
            backoff_ms: backoff
                .as_int()
                .filter(|ms| (0..=MAX_SLEEP_MS).contains(ms))?,
        }),
        ("Stop", []) => Some(Policy::Stop),
        ("Escalate", []) => Some(Policy::Escalate),
        _ => None,
    }
}

/// `Supervisor.restart(limit)`, `Supervisor.stop()`, `Supervisor.escalate()`, and
/// `Supervisor.backoff(limit, first_ms)`: a policy is a value, given to `Actor.spawn`.
/// The first three are pure functions. `backoff` makes a supervisor that waits on the
/// run's clock, so it is performed, as the `clock` effect; this makes its value.
pub(crate) fn supervisor(path: &str, args: &[Value]) -> Option<Result<Value, EvalError>> {
    let policy = |name: &str, payload: Vec<Value>| Ok(Value::variant(SUPERVISOR, name, payload));
    Some(match (path, args) {
        ("Supervisor.restart", [limit]) => restart(path, limit, &Value::int(0)),
        ("Supervisor.backoff", [limit, first_ms]) => restart(path, limit, first_ms),
        ("Supervisor.stop", []) => policy("Stop", Vec::new()),
        ("Supervisor.escalate", []) => policy("Escalate", Vec::new()),
        _ => return None,
    })
}

fn restart(path: &str, limit: &Value, backoff: &Value) -> Result<Value, EvalError> {
    let Some(limit) = limit.as_int().filter(|limit| *limit >= 0) else {
        return Err(EvalError::Other(format!(
            "`{path}` takes how many times to restart, a whole number from 0, not {limit}"
        )));
    };
    let Some(backoff) = backoff
        .as_int()
        .filter(|ms| (0..=MAX_SLEEP_MS).contains(ms))
    else {
        return Err(EvalError::Other(format!(
            "`{path}` waits a whole number of milliseconds from 0 to {MAX_SLEEP_MS} before \
             a restart, not {backoff}"
        )));
    };
    Ok(Value::variant(
        SUPERVISOR,
        "Restart",
        vec![Value::int(limit), Value::int(backoff)],
    ))
}

/// The wait before an actor's `restart`th restart: the policy's first wait, doubled for
/// each restart before it, and never longer than one `clock.sleep` may be.
fn backoff(first_ms: i64, restart: u64) -> i64 {
    let doublings = u32::try_from(restart.saturating_sub(1)).unwrap_or(u32::MAX);
    first_ms
        .saturating_mul(2i64.saturating_pow(doublings))
        .min(MAX_SLEEP_MS)
}

/// Whether a failure is the behavior's own, for its supervisor to answer. The run's
/// limits, a refusal by the broker or for a principal, an effect outside the entry
/// point's row, and a stop by the host are not: they end the run with actors as they do
/// without, so supervision never retries what was refused (§9.7).
fn supervised(error: &EvalError) -> bool {
    !matches!(
        error,
        EvalError::StepLimit(_)
            | EvalError::NativeStepLimit(_)
            | EvalError::StackOverflow(_)
            | EvalError::StackExhausted(_)
            | EvalError::Denied { .. }
            | EvalError::Ungranted { .. }
            | EvalError::NarrowsNothing { .. }
            | EvalError::PrincipalRefused(_)
            | EvalError::EffectOutsideRow { .. }
            | EvalError::PolicyRefused(_)
            | EvalError::FlowRefused(_)
            | EvalError::FlowDenied(_)
            | EvalError::DeclassifyRefused(_)
            | EvalError::Halted(_)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Running,
    /// Its supervisor stopped it.
    Stopped,
    /// It escalated: its failure went to its parent, or ended the run.
    Failed,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Stopped => "stopped",
            Status::Failed => "failed",
        }
    }
}

/// One of the run's actors.
struct Actor {
    name: Arc<str>,
    behavior: Value,
    initial: Value,
    state: Value,
    policy: Policy,
    restarts: u64,
    status: Status,
    /// The actor whose behavior spawned this one: `None` for one the run's own code
    /// spawned.
    parent: Option<usize>,
    /// Who it acts as: whoever was acting where it was spawned (§9.5).
    principal: Principal,
    /// Where it was spawned: a call of its behavior is reported there.
    spawned_at: Span,
}

/// The run's actors, and the messages waiting for them.
#[derive(Default)]
pub(crate) struct Scheduler {
    actors: Vec<Actor>,
    /// Every message sent and not yet delivered, in the order sent: to which actor, and
    /// what.
    queue: VecDeque<(usize, Value)>,
    /// The actor whose behavior is running, while one is.
    current: Option<usize>,
    pub(crate) stats: ActorStats,
}

impl Scheduler {
    /// The name of the actor whose behavior is running: what the run's interactions
    /// carry in their provenance while it does.
    pub(crate) fn acting_actor(&self) -> Option<&str> {
        self.current.map(|id| &*self.actors[id].name)
    }

    /// The name an actor spawned as `name` goes by: that name, or if another actor of
    /// this run has it, the name with the first number after it that none has —
    /// `worker#2`. An actor's name says which one acted, so no two share one, and a
    /// behavior that spawns the same name twice (after its own restart, say) is not
    /// refused for it.
    fn unique(&self, name: &str) -> Arc<str> {
        let taken = |candidate: &str| self.actors.iter().any(|actor| &*actor.name == candidate);
        if !taken(name) {
            return Arc::from(name);
        }
        // Of this many numbers, at least one is not taken: there are fewer actors.
        (2..=self.actors.len() + 2)
            .map(|n| format!("{name}#{n}"))
            .find(|candidate| !taken(candidate))
            .map_or_else(|| Arc::from(name), Arc::from)
    }

    /// The nearest actor above `id` still running, which its failure goes to.
    fn running_ancestor(&self, id: usize) -> Option<usize> {
        let mut parent = self.actors[id].parent;
        while let Some(at) = parent {
            if self.actors[at].status == Status::Running {
                return Some(at);
            }
            parent = self.actors[at].parent;
        }
        None
    }
}

impl Interpreter<'_> {
    /// The scheduler's operations: `Actor.spawn`, `.send`, `.run`, `.state`, and
    /// `.status`, reached as the `spawn` effect's default handler.
    pub(crate) fn actor_op(&mut self, path: &str, args: &[Value], span: Span) -> Flowing {
        match (path, args) {
            // A handle, a name, a behavior, and a policy are taken beneath their labels;
            // a message and a state are moved as they are (M31).
            ("Actor.spawn", [name, behavior, initial, policy]) => self.spawn(
                name.beneath(),
                behavior.beneath(),
                initial,
                policy.beneath(),
                span,
            ),
            ("Actor.send", [actor, message]) => {
                let id = self.actor_of(actor.beneath(), path, span)?;
                if self.scheduler.actors[id].status == Status::Running {
                    self.scheduler.queue.push_back((id, message.clone()));
                } else {
                    self.scheduler.stats.undelivered += 1;
                }
                Ok(Value::Unit)
            }
            ("Actor.run", []) => self.run_actors(span),
            ("Actor.state", [actor]) => {
                let id = self.actor_of(actor.beneath(), path, span)?;
                Ok(self.scheduler.actors[id].state.clone())
            }
            ("Actor.status", [actor]) => {
                let id = self.actor_of(actor.beneath(), path, span)?;
                Ok(Value::str(self.scheduler.actors[id].status.name()))
            }
            _ => Err(fail(
                EvalError::Arity {
                    name: path.to_string(),
                    expected: crate::effects::lookup(path).map_or(0, |op| op.arity),
                    got: args.len(),
                },
                span,
            )),
        }
    }

    /// Which of this run's actors a value is.
    fn actor_of(&self, value: &Value, operation: &str, span: Span) -> Result<usize, Flow> {
        match value {
            Value::Actor { id, .. } if *id < self.scheduler.actors.len() => Ok(*id),
            Value::Actor { .. } => Err(other("an actor outlived its run", span)),
            value => Err(other(
                format!(
                    "`{operation}` takes an actor, made by `Actor.spawn`, not {}",
                    value.type_name()
                ),
                span,
            )),
        }
    }

    /// How many parameters a behavior takes, if it is a function at all.
    fn behavior_takes(&self, behavior: &Value) -> Option<usize> {
        match behavior {
            Value::Fn { name } => self.fns.get(name.as_str()).map(|(sig, _)| sig.params.len()),
            Value::Closure { def, .. } => {
                self.closure_defs.get(*def).map(|(params, _)| params.len())
            }
            _ => None,
        }
    }

    /// `Actor.spawn(name, behavior, initial, policy)`: a new actor, running, with an
    /// empty mailbox. It acts as whoever is acting here, and its parent is the actor
    /// whose behavior spawned it, if one did.
    fn spawn(
        &mut self,
        name: &Value,
        behavior: &Value,
        initial: &Value,
        policy: &Value,
        span: Span,
    ) -> Flowing {
        let name = match name.as_str() {
            Some(name) if !name.trim().is_empty() => name,
            Some(_) => {
                return Err(other(
                    "an actor's name is what its interactions and its failures are reported \
                     by, so it cannot be empty",
                    span,
                ))
            }
            None => {
                return Err(other(
                    format!("an actor's name is text, not {}", name.type_name()),
                    span,
                ))
            }
        };
        match self.behavior_takes(behavior) {
            Some(2) => {}
            Some(takes) => {
                return Err(other(
                    format!(
                        "an actor's behavior is called with its state and a message, so it \
                         takes two parameters; this one takes {takes}"
                    ),
                    span,
                ))
            }
            None => {
                return Err(other(
                    format!(
                        "an actor's behavior is a function, called with its state and a \
                         message; this is {}",
                        behavior.type_name()
                    ),
                    span,
                ))
            }
        }
        let Some(policy) = policy_of(policy) else {
            return Err(other(
                format!(
                    "an actor's supervisor is `Supervisor.restart(…)`, \
                     `Supervisor.backoff(…)`, `Supervisor.stop()`, or `Supervisor.escalate()`, \
                     not {policy}"
                ),
                span,
            ));
        };
        let name = self.scheduler.unique(name);
        let id = self.scheduler.actors.len();
        let principal = self.acting().clone();
        self.scheduler.actors.push(Actor {
            name: Arc::clone(&name),
            behavior: behavior.clone(),
            initial: initial.clone(),
            state: initial.clone(),
            policy,
            restarts: 0,
            status: Status::Running,
            parent: self.scheduler.current,
            principal,
            spawned_at: span,
        });
        self.scheduler.stats.spawned += 1;
        Ok(Value::Actor { id, name })
    }

    /// `Actor.run()`: deliver every message waiting, and every message those deliveries
    /// send, in the order sent, until none is left. How many were delivered. A failure a
    /// supervisor passes to the run ends it here.
    fn run_actors(&mut self, span: Span) -> Flowing {
        if let Some(name) = self.scheduler.acting_actor() {
            return Err(other(
                format!(
                    "`Actor.run` was called in actor `{name}`'s behavior: the run's own code \
                     drives its actors, and a behavior sends messages instead"
                ),
                span,
            ));
        }
        let mut delivered: i64 = 0;
        while let Some((id, message)) = self.scheduler.queue.pop_front() {
            if self.scheduler.actors[id].status != Status::Running {
                self.scheduler.stats.undelivered += 1;
                continue;
            }
            self.deliver(id, message)?;
            delivered = delivered.saturating_add(1);
        }
        Ok(Value::int(delivered))
    }

    /// Call an actor's behavior with its state and one message. Its result is the
    /// actor's state from then on; a failure goes to its supervisor.
    fn deliver(&mut self, id: usize, message: Value) -> Result<(), Flow> {
        let actor = &self.scheduler.actors[id];
        let behavior = actor.behavior.clone();
        let state = actor.state.clone();
        let principal = actor.principal.clone();
        let at = actor.spawned_at;
        self.scheduler.stats.delivered += 1;
        // The behavior runs as its actor: as the principal that spawned it, with its
        // name on everything it does, and answered by no handler of the code that
        // drives the scheduler, which it is not running inside.
        let handlers = std::mem::take(&mut self.handlers);
        self.acting.push(principal);
        self.scheduler.current = Some(id);
        let result = self.call_value(&behavior, vec![state, message], at);
        self.scheduler.current = None;
        self.acting.pop();
        self.handlers = handlers;
        match result {
            Ok(state) => {
                self.scheduler.actors[id].state = state;
                Ok(())
            }
            Err(Flow::Fail(failure)) if supervised(&failure.error) => {
                self.scheduler.stats.failed += 1;
                self.supervise(id, failure)
            }
            Err(flow) => Err(flow),
        }
    }

    /// Answer an actor's failure as its policy says.
    fn supervise(&mut self, id: usize, failure: RuntimeError) -> Result<(), Flow> {
        let actor = &mut self.scheduler.actors[id];
        match actor.policy {
            Policy::Restart { limit, backoff_ms } if actor.restarts < limit => {
                actor.restarts += 1;
                actor.state = actor.initial.clone();
                let wait = backoff(backoff_ms, actor.restarts);
                let name = actor.name.to_string();
                self.scheduler.stats.restarted += 1;
                self.wait_to_restart(&name, wait, failure.span)
            }
            Policy::Restart { limit: 0, .. } => {
                self.escalate(id, failure, "and its supervisor allows no restart")
            }
            Policy::Restart { limit, .. } => {
                let restarts = if limit == 1 { "restart" } else { "restarts" };
                self.escalate(id, failure, &format!("again after {limit} {restarts}"))
            }
            Policy::Stop => {
                actor.status = Status::Stopped;
                self.scheduler.stats.stopped += 1;
                Ok(())
            }
            Policy::Escalate => self.escalate(id, failure, "and its supervisor escalated"),
        }
    }

    /// Pass an actor's failure up: to the nearest actor above it still running, whose
    /// supervisor answers it as that actor's own, or from the top to the run, which
    /// it ends. The failure keeps its span and its repair.
    fn escalate(&mut self, id: usize, failure: RuntimeError, how: &str) -> Result<(), Flow> {
        let actor = &mut self.scheduler.actors[id];
        actor.status = Status::Failed;
        let escalated = RuntimeError {
            error: EvalError::Escalated {
                actor: actor.name.to_string(),
                how: how.to_string(),
                error: Box::new(failure.error),
            },
            span: failure.span,
            output: Vec::new(),
            repair: failure.repair,
        };
        match self.scheduler.running_ancestor(id) {
            Some(parent) => {
                self.scheduler.stats.escalated += 1;
                self.supervise(parent, escalated)
            }
            None => Err(Flow::Fail(escalated)),
        }
    }

    /// Wait before a restart, on the run's clock: its own, which the wait moves on, or
    /// under `--real-clock` the host's, told what the wait is for. A wait is the `clock`
    /// effect wherever its policy came from, so it is held to the entry point's row.
    fn wait_to_restart(&mut self, name: &str, ms: i64, span: Span) -> Result<(), Flow> {
        if ms == 0 {
            return Ok(());
        }
        self.within_row("clock", span)?;
        if self.config.real_clock {
            self.tell("Supervisor.restart", name, None, span)?;
            self.host.sleep_ms(ms.unsigned_abs());
            self.halt_check(span)?;
        } else {
            self.slept_ms = self.slept_ms.saturating_add(ms);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_value_reads_back_as_the_policy_it_was_made_as() {
        let made = |path: &str, args: &[Value]| {
            supervisor(path, args)
                .expect("a supervisor function")
                .expect("a policy")
        };
        assert_eq!(
            policy_of(&made("Supervisor.restart", &[Value::int(3)])),
            Some(Policy::Restart {
                limit: 3,
                backoff_ms: 0
            })
        );
        assert_eq!(
            policy_of(&made(
                "Supervisor.backoff",
                &[Value::int(2), Value::int(100)]
            )),
            Some(Policy::Restart {
                limit: 2,
                backoff_ms: 100
            })
        );
        assert_eq!(policy_of(&made("Supervisor.stop", &[])), Some(Policy::Stop));
        assert_eq!(
            policy_of(&made("Supervisor.escalate", &[])),
            Some(Policy::Escalate)
        );
        assert_eq!(policy_of(&Value::int(3)), None);
        assert_eq!(
            policy_of(&Value::variant("Other", "Stop", Vec::new())),
            None
        );
    }

    #[test]
    fn a_policy_out_of_range_is_refused_where_it_is_made() {
        for (path, args) in [
            ("Supervisor.restart", vec![Value::int(-1)]),
            ("Supervisor.restart", vec![Value::str("3")]),
            ("Supervisor.backoff", vec![Value::int(1), Value::int(-5)]),
            (
                "Supervisor.backoff",
                vec![Value::int(1), Value::int(MAX_SLEEP_MS + 1)],
            ),
        ] {
            let made = supervisor(path, &args).expect("a supervisor function");
            assert!(made.is_err(), "{path} {args:?}");
        }
    }

    #[test]
    fn a_backoff_doubles_with_each_restart_and_stays_within_one_sleep() {
        assert_eq!(backoff(100, 1), 100);
        assert_eq!(backoff(100, 2), 200);
        assert_eq!(backoff(100, 4), 800);
        assert_eq!(backoff(0, 9), 0);
        assert_eq!(backoff(100, 200), MAX_SLEEP_MS);
    }

    #[test]
    fn what_the_run_itself_refuses_is_not_the_supervisor_s_to_answer() {
        assert!(supervised(&EvalError::DivisionByZero));
        assert!(supervised(&EvalError::NoMatchingArm));
        assert!(!supervised(&EvalError::StepLimit(10)));
        assert!(!supervised(&EvalError::Halted("diverged".into())));
        assert!(!supervised(&EvalError::PrincipalRefused("revoked".into())));
        assert!(!supervised(&EvalError::Denied {
            message: "outside the grant".into(),
            grant: None,
            limit: None,
        }));
    }
}

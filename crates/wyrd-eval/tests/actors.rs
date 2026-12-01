//! Actors and supervision (M24, §13.6): the run's scheduler, held to what it promises.
//!
//! - Messages are delivered one at a time, in the order they were sent, and an actor's
//!   state carries from one to the next.
//! - A behavior that fails is answered by its supervisor: restarted from its first state
//!   (after a wait on the run's clock), stopped, or escalated — to the actor that
//!   spawned it, and from the top to the run, with a diagnostic that names it.
//! - What the run itself refuses — its limits, the broker, a principal, the row — is not
//!   the supervisor's to answer: it ends the run.
//! - An actor acts as the principal that spawned it, its name is on what it does, and it
//!   is answered by no handler of the code that drives the scheduler.

use std::path::{Path, PathBuf};

use wyrd_eval::{
    run_in_world, run_module, ActorStats, EvalError, Grants, Host, HttpRequest, HttpResponse,
    ModelAnswer, ModelCall, Provenance, Run, RunConfig, RuntimeError, Value,
};
use wyrd_store::Principal;
use wyrd_syntax::parse;

/// Parse and check `src` (which must check cleanly), then run its `main` with `config`.
fn attempt(src: &str, config: RunConfig) -> Result<Run, RuntimeError> {
    let parsed = parse(src);
    assert!(
        parsed.diagnostics.is_empty(),
        "{src}\n{:#?}",
        parsed.diagnostics
    );
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "{src}\n{:#?}",
        checked.diagnostics
    );
    run_module(&parsed.module, "main", config)
}

fn run(src: &str) -> Run {
    attempt(src, RunConfig::default()).unwrap_or_else(|failure| panic!("{src}\n{failure:?}"))
}

fn failure(src: &str) -> RuntimeError {
    match attempt(src, RunConfig::default()) {
        Ok(run) => panic!("expected the run to fail, and it gave {}\n{src}", run.value),
        Err(failure) => failure,
    }
}

/// The source a span covers.
fn at(src: &str, failure: &RuntimeError) -> String {
    src[failure.span.start as usize..failure.span.end as usize].to_string()
}

#[test]
fn messages_are_delivered_in_the_order_sent_and_the_state_carries() {
    let ran = run(r#"module m
fn main() {
    let log = Actor.spawn("log", fn(text, line) { text ++ line ++ ";" }, "", Supervisor.escalate())
    Actor.send(log, "a")
    Actor.send(log, "b")
    Actor.send(log, "c")
    let delivered = Actor.run()
    [delivered, Actor.state(log)]
}
"#);
    assert_eq!(ran.value.to_string(), "[3, \"a;b;c;\"]");
    assert_eq!(
        ran.actors,
        ActorStats {
            spawned: 1,
            delivered: 3,
            ..ActorStats::default()
        }
    );
}

#[test]
fn what_a_behavior_sends_is_delivered_after_what_was_already_waiting() {
    // One queue for the whole run: a message sent while another is being delivered goes
    // to the back of it, whichever actor it is for.
    let ran = run(r#"module m
fn main() {
    let log = Actor.spawn("log", fn(text, line) { text ++ line ++ " " }, "", Supervisor.escalate())
    let echo = Actor.spawn("echo", fn(count, n) {
        Actor.send(log, "echo:" ++ n)
        count + 1
    }, 0, Supervisor.escalate())
    Actor.send(echo, 1)
    Actor.send(log, "main")
    Actor.send(echo, 2)
    Actor.run()
    Actor.state(log)
}
"#);
    assert_eq!(ran.value.to_string(), "main echo:1 echo:2 ");
}

#[test]
fn nothing_is_delivered_until_the_run_asks() {
    let ran = run(r#"module m
fn main() {
    let sum = Actor.spawn("sum", fn(total, n) { total + n }, 0, Supervisor.escalate())
    Actor.send(sum, 5)
    let before = Actor.state(sum)
    Actor.run()
    [before, Actor.state(sum), Actor.run()]
}
"#);
    assert_eq!(ran.value.to_string(), "[0, 5, 0]");
}

#[test]
fn a_restarted_actor_starts_again_from_its_first_state_and_goes_on() {
    let ran = run(r#"module m
fn main() {
    let counter = Actor.spawn("counter", fn(total, n) { total + 100 / n }, 1000, Supervisor.restart(3))
    Actor.send(counter, 4)
    Actor.send(counter, 0)
    Actor.send(counter, 5)
    Actor.run()
    [Actor.state(counter), Actor.status(counter)]
}
"#);
    // 1000 + 25, then the division by zero: back to 1000, and on to 1000 + 20.
    assert_eq!(ran.value.to_string(), "[1020, \"running\"]");
    assert_eq!(ran.actors.failed, 1);
    assert_eq!(ran.actors.restarted, 1);
}

#[test]
fn a_restart_waits_on_the_runs_clock_twice_as_long_each_time() {
    let ran = run(r#"module m
fn main() {
    let flaky = Actor.spawn("flaky", fn(state, n) { 1 / n }, 0, Supervisor.backoff(3, 100))
    Actor.send(flaky, 0)
    Actor.send(flaky, 0)
    Actor.send(flaky, 0)
    Actor.run()
    clock.now()
}
"#);
    // The waits are 100, 200, and 400 ms on the run's own clock, which starts at 0.
    assert_eq!(ran.value, Value::int(700));
    assert_eq!(ran.actors.restarted, 3);
}

#[test]
fn a_supervisor_that_waits_is_the_clock_effect_and_its_wait_is_held_to_the_row() {
    // Making one is charged `clock`, as `clock.sleep` is.
    let parsed = parse("module m\nfn main() {\n    Supervisor.backoff(3, 100)\n}\n");
    let checked = wyrd_check::check_module(&parsed.module);
    assert_eq!(
        checked
            .effects_of("main")
            .map(wyrd_check::EffectRow::to_vec),
        Some(vec!["clock".to_string()])
    );
    // A policy made some other way (here, by an enum of the program's own with that
    // name) still waits only within the row.
    let src = r#"module m
enum Supervisor { Restart(Int, Int) }
fn main() {
    let a = Actor.spawn("a", fn(state, n) { 1 / n }, 0, Supervisor.Restart(2, 100))
    Actor.send(a, 0)
    Actor.run()
}
"#;
    let config = RunConfig {
        effect_bound: Some(["spawn".to_string()].into()),
        ..RunConfig::default()
    };
    let stopped = attempt(src, config).expect_err("outside the row");
    assert_eq!(
        stopped.error,
        EvalError::EffectOutsideRow {
            effect: "clock".into(),
            row: "spawn".into(),
        }
    );
}

#[test]
fn an_actor_that_fails_past_its_limit_ends_the_run_with_a_diagnostic_naming_it() {
    let src = r#"module m
fn main() {
    let counter = Actor.spawn("counter", fn(total, n) { total + 100 / n }, 0, Supervisor.restart(1))
    Actor.send(counter, 0)
    Actor.send(counter, 0)
    Actor.send(counter, 5)
    Actor.run()
}
"#;
    let stopped = failure(src);
    assert_eq!(stopped.error.code(), "W3010");
    assert_eq!(
        stopped.error.to_string(),
        "actor `counter` failed again after 1 restart: division by zero"
    );
    // Where it went wrong is where the behavior went wrong.
    assert_eq!(at(src, &stopped), "100 / n");

    let src = r#"module m
fn main() {
    let once = Actor.spawn("once", fn(total, n) { total + 100 / n }, 0, Supervisor.escalate())
    Actor.send(once, 0)
    Actor.run()
}
"#;
    assert_eq!(
        failure(src).error.to_string(),
        "actor `once` failed and its supervisor escalated: division by zero"
    );
    let src = r#"module m
fn main() {
    let never = Actor.spawn("never", fn(total, n) { total + 100 / n }, 0, Supervisor.restart(0))
    Actor.send(never, 0)
    Actor.run()
}
"#;
    assert_eq!(
        failure(src).error.to_string(),
        "actor `never` failed and its supervisor allows no restart: division by zero"
    );
}

#[test]
fn an_escalated_failure_keeps_its_repair() {
    // The same mistake, made by the run's own code and by an actor's behavior: the
    // escalated failure offers the edit the plain one does.
    // The checker rejects both; run unchecked, the run meets the mistake and names the
    // edit.
    let unchecked = |src: &str| {
        run_module(&parse(src).module, "main", RunConfig::default()).expect_err("it fails")
    };
    let plain = unchecked("module m\nfn main() {\n    let xs = [1, 2]\n    xs.first() + 1\n}\n");
    assert_eq!(plain.error.code(), "W3003");
    let in_actor = unchecked(
        r#"module m
fn main() {
    let a = Actor.spawn("a", fn(state, xs) { xs.first() + 1 }, 0, Supervisor.escalate())
    Actor.send(a, [1, 2])
    Actor.run()
}
"#,
    );
    assert_eq!(in_actor.error.code(), "W3010");
    let EvalError::Escalated { error, .. } = &in_actor.error else {
        panic!("{:?}", in_actor.error);
    };
    assert_eq!(**error, plain.error);
    let (plain, in_actor) = (
        plain.repair.expect("a repair"),
        in_actor.repair.expect("kept"),
    );
    assert_eq!(plain.replacement, in_actor.replacement);
    assert_eq!(plain.description, in_actor.description);
}

#[test]
fn a_failure_escalated_to_a_parent_is_answered_by_the_parents_supervisor() {
    let src = r#"module m
fn main() {
    let parent = Actor.spawn("parent", fn(kids, n) {
        let kid = Actor.spawn("child", fn(total, m) { total + 100 / m }, 0, Supervisor.escalate())
        Actor.send(kid, n)
        Actor.send(kid, 1)
        kids.len() + 1
    }, 0, Supervisor.restart(5))
    Actor.send(parent, 0)
    Actor.run()
    [Actor.state(parent), Actor.status(parent)]
}
"#;
    // The child fails on its first message and escalates: its parent's supervisor
    // restarts the parent, and the child is left failed, its second message undelivered.
    let ran = run(&src.replace("kids.len() + 1", "kids + 1"));
    assert_eq!(ran.value.to_string(), "[0, \"running\"]");
    assert_eq!(
        ran.actors,
        ActorStats {
            spawned: 2,
            delivered: 2,
            failed: 1,
            restarted: 1,
            escalated: 1,
            undelivered: 1,
            ..ActorStats::default()
        }
    );
}

#[test]
fn a_parent_that_escalates_in_turn_passes_the_failure_to_the_run() {
    let src = r#"module m
fn main() {
    let parent = Actor.spawn("parent", fn(kids, n) {
        let kid = Actor.spawn("child", fn(total, m) { total + 100 / m }, 0, Supervisor.escalate())
        Actor.send(kid, n)
        kids + 1
    }, 0, Supervisor.escalate())
    Actor.send(parent, 0)
    Actor.run()
}
"#;
    let stopped = failure(src);
    assert_eq!(stopped.error.code(), "W3010");
    assert_eq!(
        stopped.error.to_string(),
        "actor `parent` failed and its supervisor escalated: actor `child` failed and its \
         supervisor escalated: division by zero"
    );
    assert_eq!(at(src, &stopped), "100 / m");
}

#[test]
fn a_stopped_actor_keeps_its_last_state_and_receives_nothing_more() {
    let ran = run(r#"module m
fn main() {
    let a = Actor.spawn("a", fn(total, n) { total + 100 / n }, 0, Supervisor.stop())
    Actor.send(a, 50)
    Actor.send(a, 0)
    Actor.send(a, 10)
    Actor.run()
    Actor.send(a, 20)
    [Actor.state(a), Actor.status(a), Actor.run()]
}
"#);
    assert_eq!(ran.value.to_string(), "[2, \"stopped\", 0]");
    assert_eq!(ran.actors.stopped, 1);
    assert_eq!(ran.actors.undelivered, 2);
}

#[test]
fn what_the_run_itself_refuses_ends_the_run_whatever_the_supervisor_says() {
    // The run's budget of steps is the operator's, not the actor's.
    let src = r#"module m
fn main() {
    let spin = Actor.spawn("spin", fn(state, n) {
        var i = 0
        while true {
            i += 1
        }
        i
    }, 0, Supervisor.restart(5))
    Actor.send(spin, 1)
    Actor.run()
}
"#;
    let config = RunConfig {
        step_limit: 5_000,
        ..RunConfig::default()
    };
    let stopped = attempt(src, config).expect_err("the budget is spent");
    assert_eq!(stopped.error, EvalError::StepLimit(5_000));

    // An effect outside the entry point's row stops the run, as it does without actors.
    let src = r#"module m
fn main() {
    let talk = Actor.spawn("talk", fn(state, n) {
        io.print(n)
        state
    }, 0, Supervisor.restart(5))
    Actor.send(talk, 1)
    Actor.run()
}
"#;
    let config = RunConfig {
        effect_bound: Some(["spawn".to_string()].into()),
        ..RunConfig::default()
    };
    let stopped = attempt(src, config).expect_err("outside the row");
    assert!(
        matches!(stopped.error, EvalError::EffectOutsideRow { .. }),
        "{:?}",
        stopped.error
    );
}

#[test]
fn only_the_runs_own_code_drives_the_scheduler() {
    let stopped = failure(
        r#"module m
fn main() {
    let a = Actor.spawn("a", fn(state, n) { Actor.run() }, 0, Supervisor.escalate())
    Actor.send(a, 1)
    Actor.run()
}
"#,
    );
    assert_eq!(stopped.error.code(), "W3010");
    assert!(
        stopped
            .error
            .to_string()
            .contains("`Actor.run` was called in actor `a`'s behavior"),
        "{}",
        stopped.error
    );
}

#[test]
fn a_behavior_is_answered_by_its_own_handlers_and_not_by_those_around_the_scheduler() {
    // With seed 0, the run's first draw below 1000 is this.
    let first = run("module m\nfn main() { random.next_int(1000) }").value;
    assert_ne!(first, Value::int(4));
    let ran = run(r#"module m
fn main() {
    let draw = Actor.spawn("draw", fn(state, n) { random.next_int(n) }, 0, Supervisor.escalate())
    let own = Actor.spawn("own", fn(state, n) {
        handle random.next_int(n) {
            random.next_int(bound) -> resume(7)
        }
    }, 0, Supervisor.escalate())
    Actor.send(draw, 1000)
    Actor.send(own, 1000)
    handle Actor.run() {
        random.next_int(bound) -> resume(4)
    }
    [Actor.state(draw), Actor.state(own)]
}
"#);
    assert_eq!(ran.value, Value::list(vec![first, Value::int(7)]));
}

#[test]
fn a_second_actor_of_the_same_name_is_given_a_number() {
    let ran = run(r#"module m
fn main() {
    let keep = fn(state, n) { state }
    [
        Actor.spawn("worker", keep, 0, Supervisor.stop()),
        Actor.spawn("worker", keep, 0, Supervisor.stop()),
        Actor.spawn("worker", keep, 0, Supervisor.stop()),
    ]
}
"#);
    assert_eq!(
        ran.value.to_string(),
        "[<actor worker>, <actor worker#2>, <actor worker#3>]"
    );
    let json = serde_json::to_value(&ran.value).unwrap();
    assert_eq!(json["items"][1]["kind"], "actor");
    assert_eq!(json["items"][1]["name"], "worker#2");
}

#[test]
fn what_is_not_an_actor_a_behavior_or_a_policy_is_refused_where_the_actor_is_made() {
    for (args, says) in [
        (
            r#""", fn(s, m) { s }, 0, Supervisor.stop()"#,
            "cannot be empty",
        ),
        (
            r#""a", fn(s) { s }, 0, Supervisor.stop()"#,
            "takes two parameters; this one takes 1",
        ),
        (
            r#""a", 5, 0, Supervisor.stop()"#,
            "a function, called with its state and a message; this is Int",
        ),
        (r#""a", fn(s, m) { s }, 0, 3"#, "not 3"),
    ] {
        let stopped = failure(&format!(
            "module m\nfn main() {{\n    Actor.spawn({args})\n}}\n"
        ));
        assert!(
            stopped.error.to_string().contains(says),
            "{args}: {}",
            stopped.error
        );
    }
    let stopped = failure("module m\nfn main() {\n    Actor.send(5, 1)\n}\n");
    assert!(
        stopped
            .error
            .to_string()
            .contains("`Actor.send` takes an actor"),
        "{}",
        stopped.error
    );
    let stopped = failure("module m\nfn main() {\n    Supervisor.restart(-1)\n}\n");
    assert!(
        stopped.error.to_string().contains("a whole number from 0"),
        "{}",
        stopped.error
    );
}

/// A host whose files all hold the same text, and which keeps what it is told about
/// each interaction.
#[derive(Default)]
struct Desk {
    told: Vec<Provenance>,
}

impl Host for Desk {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(Path::new("/work"), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        Ok("text".to_string())
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        true
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        Err("no network here".to_string())
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err("no model here".to_string())
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }

    fn now_ms(&mut self) -> i64 {
        0
    }

    fn sleep_ms(&mut self, _ms: u64) {}

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.told.push(provenance.clone());
    }
}

#[test]
fn an_actor_acts_as_the_principal_that_spawned_it_with_its_name_on_what_it_does() {
    let src = r#"module m
fn main(me: Principal, fs: Fs) {
    let bot = me.derive("agent:bot")
    let reader = as bot {
        Actor.spawn("reader", fn(count, path) {
            fs.read(path).unwrap()
            count + 1
        }, 0, Supervisor.escalate())
    }
    Actor.send(reader, "data/a.txt")
    fs.read("data/b.txt").unwrap()
    Actor.run()
}
"#;
    let parsed = parse(src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let config = RunConfig {
        principal: Principal::parse("human:satchel").unwrap(),
        grants: Grants::parse(&["fs.read=data"]).unwrap(),
        ..RunConfig::default()
    };
    let mut desk = Desk::default();
    run_in_world(&parsed.module, "main", config, &mut desk).expect("the run finishes");
    let reads: Vec<(&str, &str, &str)> = desk
        .told
        .iter()
        .filter(|told| told.operation == "Fs.read")
        .map(|told| {
            (
                told.target.as_str(),
                told.principal.as_str(),
                told.actor.as_str(),
            )
        })
        .collect();
    // The run's own read is the run's principal's, in no actor. The actor's read is
    // done as `bot`, which spawned it, though the run's own code delivered the message.
    assert_eq!(
        reads,
        [
            ("data/b.txt", "human:satchel", ""),
            ("data/a.txt", "human:satchel/agent:bot", "reader"),
        ]
    );
}

#[test]
fn an_actor_whose_spawner_was_revoked_does_nothing_and_is_not_restarted() {
    let src = r#"module m
fn main(me: Principal, fs: Fs) {
    let bot = me.derive("agent:bot")
    let reader = as bot {
        Actor.spawn("reader", fn(count, path) {
            fs.read(path).unwrap()
            count + 1
        }, 0, Supervisor.restart(5))
    }
    bot.revoke()
    Actor.send(reader, "data/a.txt")
    Actor.run()
}
"#;
    let parsed = parse(src);
    let config = RunConfig {
        principal: Principal::parse("human:satchel").unwrap(),
        grants: Grants::parse(&["fs.read=data"]).unwrap(),
        ..RunConfig::default()
    };
    let mut desk = Desk::default();
    let stopped =
        run_in_world(&parsed.module, "main", config, &mut desk).expect_err("bot was revoked");
    assert!(
        matches!(stopped.error, EvalError::PrincipalRefused(_)),
        "{:?}",
        stopped.error
    );
    assert!(
        !desk.told.iter().any(|told| told.operation == "Fs.read"),
        "{:?}",
        desk.told
    );
}

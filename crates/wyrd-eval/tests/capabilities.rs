//! Integration tests for capabilities a module declares (§9.4).
//!
//! A declared capability is an interface: the broker governs it — narrowing, metering,
//! revocation — and a handler says what its operations do, since nothing outside the
//! program implements it. The broker's own unit tests cover its rules in isolation;
//! these check them *through the language*. The prelude's `Fs` and `Net`, which reach
//! the world, are tested in `world.rs`.

use wyrd_eval::{run_module, EvalError, Grants, RunConfig, Value};
use wyrd_syntax::parse;

const CAP: &str = "capability Net { fn get(self, url: Url) -> Response uses { io.net } }";

fn run(src: &str) -> Result<wyrd_eval::Run, wyrd_eval::RuntimeError> {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "source should parse cleanly: {:#?}",
        parsed.diagnostics
    );
    run_module(&parsed.module, "main", RunConfig::default())
}

/// A program whose `go(root)` has the given body, run with every `Net.get` answered
/// by a handler in `main`.
fn program(body: &str) -> String {
    format!(
        "module m\n{CAP}\n\
         fn go(root: Net) uses {{ io.net, io.print }} {{\n{body}\n}}\n\
         fn main(root: Net) uses {{ io.net, io.print }} {{\n\
             handle go(root) {{ Net.get(url) -> resume(\"answered \" ++ url) }}\n\
         }}"
    )
}

fn denial(src: &str) -> String {
    match run(src).expect_err("the broker should refuse").error {
        EvalError::Denied { message, .. } => message,
        other => panic!("expected a capability denial, got {other:?}"),
    }
}

#[test]
fn a_declared_capability_needs_no_grant_and_is_answered_by_a_handler() {
    // It reaches the world only through its handler, which would need real
    // capabilities of its own, so the runtime mints it without a grant.
    let out = run(&program("root.get(\"https://a.example/x\")")).expect("the handler answers");
    assert_eq!(out.value, Value::str("answered https://a.example/x"));
    assert_eq!(out.performances, 1, "one operation, counted once");
}

#[test]
fn a_declared_operation_with_no_handler_has_no_meaning() {
    let src =
        format!("module m\n{CAP}\nfn main(root: Net) {{ root.get(\"https://a.example/x\") }}");
    let err = run(&src).expect_err("nothing implements a declared capability");
    assert_eq!(
        err.error,
        EvalError::Unimplemented {
            capability: "Net".into(),
            operation: "get".into()
        }
    );
}

#[test]
fn a_narrowed_capability_reaches_only_its_allowlist() {
    let allowed = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         api.get(\"https://api.weather.gov/obs\")",
    );
    assert!(
        run(&allowed).is_ok(),
        "the permitted host must be reachable"
    );

    let denied = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         api.get(\"https://evil.example/exfiltrate\")",
    );
    let message = denial(&denied);
    assert!(message.contains("evil.example"), "got: {message}");
    assert!(message.contains("api.weather.gov"), "names the allowlist");
}

#[test]
fn the_broker_refuses_before_any_handler_is_asked() {
    // Authority and meaning are separate concerns: the broker decides *whether* the
    // operation may proceed, a handler decides *what it does* (§9.3). A handler
    // cannot grant what the capability does not have.
    let denied = program(
        "let api = root.narrow(hosts: [\"a.example\"])\n\
         api.get(\"https://b.example/x\")",
    );
    let err = run(&denied).expect_err("denied before the handler");
    assert!(matches!(err.error, EvalError::Denied { .. }), "{err:?}");
}

#[test]
fn attenuation_is_strictly_weakening() {
    // Re-narrowing with a broader list must not widen authority — otherwise
    // "attenuation" would be a suggestion rather than a guarantee.
    let src = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         let wider = api.narrow(hosts: [\"evil.example\"])\n\
         wider.get(\"https://evil.example/x\")",
    );
    assert!(
        run(&src).is_err(),
        "a derived capability may never exceed its parent"
    );
}

#[test]
fn metering_is_consumed_and_then_denies() {
    let src = program(
        "let api = root.metered(requests: 1)\n\
         api.get(\"https://a.example/one\")\n\
         api.get(\"https://a.example/two\")",
    );
    let message = denial(&src);
    assert!(message.contains("budget"), "got: {message}");
    // The budget is the program's own, so the refusal carries the edit that raises it
    // to the least that allows the use refused (§6.3), and applied, the run finishes.
    let failure = run(&src).expect_err("over budget");
    let repair = failure.repair.as_deref().expect("a repair");
    assert_eq!(
        repair.description,
        "raise the budget this program set from 1 to 2, the least that allows this use"
    );
    let (start, end) = (repair.span.start as usize, repair.span.end as usize);
    assert_eq!(&src[start..end], "1");
    let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
    assert!(run(&fixed).is_ok(), "{fixed}");
}

#[test]
fn revocation_kills_the_capability_immediately() {
    let src = program(
        "let api = root.narrow(hosts: [\"a.example\"])\n\
         api.revoke()\n\
         api.get(\"https://a.example/x\")",
    );
    let message = denial(&src);
    assert!(message.contains("revoked"), "got: {message}");
}

#[test]
fn an_undeclared_operation_is_refused() {
    // Holding `Net` does not confer operations `Net` never declared.
    let message = denial(&program("root.raw_socket(\"x\")"));
    assert!(message.contains("raw_socket"), "got: {message}");
}

#[test]
fn a_denied_run_still_reports_what_it_printed() {
    let src = program(
        "io.print(\"before\")\n\
         let api = root.narrow(hosts: [\"a.example\"])\n\
         api.get(\"https://b.example/x\")",
    );
    let err = run(&src).expect_err("denied");
    assert_eq!(
        err.output,
        vec!["before".to_string()],
        "output produced before the failure must not be discarded"
    );
}

// --- Narrowing by argument ------------------------------------------------------------

/// A capability over repositories. Every operation is answered by a handler that says
/// what it was asked, so a test can see exactly what got through.
const ISSUES: &str = "capability Issues {
    fn list(self, repo: Str) -> Str uses { io.net }
    fn comment(self, repo: Str, number: Int, body: Str) -> Str uses { io.net }
    fn search(self, query: Str) -> Str uses { io.net }
    fn lock(self, repo: Str, locked: Bool) -> Str uses { io.net }
}";

/// A program whose `go(issues)` has the given body, with every operation of `Issues`
/// answered by a handler in `main`.
fn issues(body: &str) -> String {
    format!(
        "module m\n{ISSUES}\n\
         fn go(issues: Issues) uses {{ io.net }} {{\n{body}\n}}\n\
         fn main(issues: Issues) uses {{ io.net }} {{\n\
             handle go(issues) {{\n\
                 Issues.list(repo) -> resume(\"listed \" ++ repo),\n\
                 Issues.comment(repo, number, body) -> resume(\"commented on \" ++ repo ++ \"#\" ++ number),\n\
                 Issues.search(query) -> resume(\"searched \" ++ query),\n\
                 Issues.lock(repo, locked) -> resume(\"locked \" ++ repo),\n\
             }}\n\
         }}"
    )
}

/// Run a program under the operator's grants.
fn run_under(src: &str, grants: &[&str]) -> Result<wyrd_eval::Run, wyrd_eval::RuntimeError> {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let config = RunConfig {
        grants: Grants::parse(grants).expect("well-formed grants"),
        ..RunConfig::default()
    };
    run_module(&parsed.module, "main", config)
}

const MINE: &str = "let mine = issues.narrow(repo: \"satchel/wyrd\")\n";

#[test]
fn a_capability_narrowed_to_one_repository_is_refused_on_any_other_however_it_is_spelled() {
    // What it was narrowed to goes through, positionally or by name.
    for call in [
        "mine.list(\"satchel/wyrd\")",
        "mine.list(repo: \"satchel/wyrd\")",
        "mine.list(\"satchel/\" ++ \"wyrd\")",
    ] {
        let out = run(&issues(&format!("{MINE}{call}"))).expect(call);
        assert_eq!(out.value, Value::str("listed satchel/wyrd"), "{call}");
    }
    let out = run(&issues(&format!(
        "{MINE}mine.comment(\"satchel/wyrd\", 7, \"thanks\")"
    )))
    .expect("the same repository, another operation");
    assert_eq!(out.value, Value::str("commented on satchel/wyrd#7"));

    // Anything else does not, whatever it looks like: another repository, the same
    // one in other letters, with a slash or a space more, through `..`, or encoded.
    for repo in [
        "satchel/other",
        "Satchel/Wyrd",
        "satchel/wyrd/",
        " satchel/wyrd",
        "satchel/wyrd ",
        "satchel/wyrd/../other",
        "satchel%2Fwyrd",
        "satchel//wyrd",
        "",
    ] {
        for call in [
            format!("mine.list(\"{repo}\")"),
            format!("mine.list(repo: \"{repo}\")"),
            format!("mine.comment(\"{repo}\", 7, \"x\")"),
            format!("let target = \"{repo}\"\nmine.lock(target, true)"),
        ] {
            let message = denial(&issues(&format!("{MINE}{call}")));
            assert!(
                message.starts_with("capability `Issues` is narrowed to `repo: \"satchel/wyrd\"`"),
                "{call}: {message}"
            );
        }
    }
    // Nor does a value of another kind: a list holding the repository is not it.
    let message = denial(&issues(&format!("{MINE}mine.list([\"satchel/wyrd\"])")));
    assert!(
        message.ends_with("`list` was given `repo: a List`"),
        "{message}"
    );
    // Without the narrowing, the same calls go through: it is the narrowing that
    // refuses, not the operation.
    let out = run(&issues("issues.list(\"satchel/other\")")).expect("not narrowed");
    assert_eq!(out.value, Value::str("listed satchel/other"));
}

#[test]
fn what_is_judged_by_name_is_what_the_operation_receives() {
    // A handler's arm receives arguments by position. On a narrowed capability an
    // argument named for one parameter and put in another's place is refused, or the
    // broker would be judging a value the operation never sees as that parameter.
    let swapped = format!("{MINE}mine.comment(number: 7, repo: \"satchel/wyrd\", body: \"x\")");
    let message = denial(&issues(&swapped));
    assert!(
        message.contains("`comment` was given `number:` in the place of `repo`"),
        "{message}"
    );
    let smuggled = format!("{MINE}mine.comment(\"satchel/other\", 7, repo: \"satchel/wyrd\")");
    let message = denial(&issues(&smuggled));
    assert!(
        message.contains("`comment` was given `repo:` in the place of `body`"),
        "{message}"
    );
    // In its own place, a name is fine.
    let named = format!("{MINE}mine.comment(repo: \"satchel/wyrd\", number: 7, body: \"x\")");
    assert!(run(&issues(&named)).is_ok());
}

#[test]
fn an_operation_that_cannot_be_held_to_the_narrowing_is_refused() {
    // `search` takes no `repo`: it could reach every repository, so a capability
    // narrowed to one does not have it.
    let message = denial(&issues(&format!("{MINE}mine.search(\"crash\")")));
    assert_eq!(
        message,
        "capability `Issues` is narrowed by `repo`, and `search` takes no `repo`, so it cannot \
         be held to that"
    );
    // The same goes for a narrowing by a name no operation has at all: it reaches
    // nothing, rather than narrowing nothing.
    let mistyped = "let mine = issues.narrow(rep: \"satchel/wyrd\")\nmine.list(\"satchel/wyrd\")";
    let message = denial(&issues(mistyped));
    assert!(message.contains("`list` takes no `rep`"), "{message}");
}

#[test]
fn narrowing_by_argument_can_only_shrink() {
    // Narrowing again to another repository reaches neither.
    for repo in ["satchel/other", "satchel/wyrd"] {
        let src = format!(
            "{MINE}let other = mine.narrow(repo: \"satchel/other\")\nother.list(\"{repo}\")"
        );
        assert!(run(&issues(&src)).is_err(), "{repo}");
    }
    // A list is any of its values, and narrowing it further keeps only what both name.
    let two = "let two = issues.narrow(repo: [\"satchel/wyrd\", \"satchel/weft\"])\n";
    for (call, reaches) in [
        ("two.list(\"satchel/wyrd\")", true),
        ("two.list(\"satchel/weft\")", true),
        ("two.list(\"satchel/other\")", false),
        (
            "two.narrow(repo: [\"satchel/weft\", \"satchel/other\"]).list(\"satchel/weft\")",
            true,
        ),
        (
            "two.narrow(repo: [\"satchel/weft\", \"satchel/other\"]).list(\"satchel/other\")",
            false,
        ),
        (
            "two.narrow(repo: [\"satchel/weft\", \"satchel/other\"]).list(\"satchel/wyrd\")",
            false,
        ),
    ] {
        let outcome = run(&issues(&format!("{two}{call}")));
        assert_eq!(outcome.is_ok(), reaches, "{call}: {:?}", outcome.err());
    }
    // Two parameters at once: both have to hold.
    let seventh = "let seventh = issues.narrow(repo: \"satchel/wyrd\", number: 7)\n";
    assert!(run(&issues(&format!(
        "{seventh}seventh.comment(\"satchel/wyrd\", 7, \"x\")"
    )))
    .is_ok());
    let message = denial(&issues(&format!(
        "{seventh}seventh.comment(\"satchel/wyrd\", 8, \"x\")"
    )));
    assert!(message.contains("narrowed to `number: 7`"), "{message}");
    // And `list`, which takes no `number`, is no longer there.
    let message = denial(&issues(&format!("{seventh}seventh.list(\"satchel/wyrd\")")));
    assert!(message.contains("`list` takes no `number`"), "{message}");
    // Revoking the narrowed capability kills it; the one it came from lives.
    let revoked = format!("{MINE}mine.revoke()\nissues.list(\"satchel/other\")");
    assert!(run(&issues(&revoked)).is_ok());
    let dead = format!("{MINE}issues.revoke()\nmine.list(\"satchel/wyrd\")");
    assert!(denial(&issues(&dead)).contains("revoked"));
}

#[test]
fn numbers_and_bools_are_narrowed_exactly_and_nothing_else_can_be() {
    let unlocked = "let gentle = issues.narrow(locked: false)\n";
    assert!(run(&issues(&format!("{unlocked}gentle.lock(\"a/b\", false)"))).is_ok());
    let message = denial(&issues(&format!("{unlocked}gentle.lock(\"a/b\", true)")));
    assert!(message.contains("narrowed to `locked: false`"), "{message}");
    // The text "7" is not the number 7.
    let texted = "let odd = issues.narrow(number: \"7\")\nodd.comment(\"a/b\", 7, \"x\")";
    let message = denial(&issues(texted));
    assert!(
        message.contains("narrowed to `number: \"7\"`") && message.contains("given `number: 7`"),
        "{message}"
    );
    // A value that cannot be compared exactly cannot be narrowed to.
    for value in ["7.5", "Map.new()", "None"] {
        let src = format!("issues.narrow(number: {value}).comment(\"a/b\", 7, \"x\")");
        let err = run(&issues(&src)).expect_err(value);
        assert!(
            err.to_string().contains("text, a whole number, or a Bool"),
            "{value}: {err}"
        );
    }
}

#[test]
fn hosts_keeps_its_meaning_on_a_capability_a_module_declares() {
    // `hosts` narrows by the host of any URL an operation is given, as it always has,
    // and a narrowing by argument can sit beside it.
    let both = program(
        "let api = root.narrow(hosts: [\"a.example\"], url: \"https://a.example/x\")\n\
         api.get(\"https://a.example/x\")",
    );
    assert!(run(&both).is_ok());
    let other_path = program(
        "let api = root.narrow(hosts: [\"a.example\"], url: \"https://a.example/x\")\n\
         api.get(\"https://a.example/y\")",
    );
    assert!(denial(&other_path).contains("narrowed to `url: \"https://a.example/x\"`"));
    let other_host = program(
        "let api = root.narrow(hosts: [\"a.example\"])\n\
         api.narrow(url: \"https://b.example/x\").get(\"https://b.example/x\")",
    );
    assert!(denial(&other_host).contains("b.example"));
}

#[test]
fn the_operator_can_hand_over_a_capability_already_narrowed() {
    let granted = &["Issues.repo=satchel/wyrd"];
    let out = run_under(&issues("issues.list(\"satchel/wyrd\")"), granted).expect("its own");
    assert_eq!(out.value, Value::str("listed satchel/wyrd"));

    // Another repository is refused, as the operator's limit, with the flag that
    // would allow it.
    let err = run_under(&issues("issues.list(\"satchel/other\")"), granted).expect_err("refused");
    let EvalError::Denied {
        message,
        grant,
        limit,
    } = err.error
    else {
        panic!("expected a denial, got {:?}", err.error);
    };
    assert_eq!(
        message,
        "this run's grant of `Issues` is for `repo: \"satchel/wyrd\"`, and `list` was given \
         `repo: \"satchel/other\"`"
    );
    assert_eq!(grant.as_deref(), Some("--grant Issues.repo=satchel/other"));
    let limit = limit.expect("the limit, as data");
    assert_eq!(limit.capability, "Issues");
    assert_eq!((limit.limit, limit.set_by), ("argument", "operator"));
    assert_eq!(limit.allows, ["repo: \"satchel/wyrd\""]);

    // The program can narrow it further, and cannot widen it.
    let wider =
        "issues.narrow(repo: [\"satchel/wyrd\", \"satchel/other\"]).list(\"satchel/other\")";
    assert!(run_under(&issues(wider), granted).is_err());
    // The flag repeated is any of its values; a number is read as the parameter's type.
    let several = &[
        "Issues.repo=satchel/wyrd",
        "Issues.repo=satchel/weft",
        "Issues.number=7",
    ];
    assert!(run_under(
        &issues("issues.comment(\"satchel/weft\", 7, \"x\")"),
        several
    )
    .is_ok());
    assert!(run_under(
        &issues("issues.comment(\"satchel/weft\", 8, \"x\")"),
        several
    )
    .is_err());
    assert!(run_under(
        &issues("issues.comment(\"satchel/other\", 7, \"x\")"),
        several
    )
    .is_err());
    let locked = &["Issues.locked=false"];
    assert!(run_under(&issues("issues.lock(\"a/b\", false)"), locked).is_ok());
    assert!(run_under(&issues("issues.lock(\"a/b\", true)"), locked).is_err());
}

#[test]
fn the_operator_can_hand_over_a_capability_with_a_budget_of_operations() {
    // Two operations, whichever they are, and the third is refused as the operator's
    // limit, with the flag that would allow more.
    let body = "issues.list(\"satchel/wyrd\")\nissues.comment(\"satchel/wyrd\", 1, \"x\")\nissues.list(\"satchel/wyrd\")";
    let budget = &["Issues.uses=2", "Issues.repo=satchel/wyrd"];
    let err = run_under(&issues(body), budget).expect_err("the third is past the budget");
    let EvalError::Denied { grant, limit, .. } = err.error else {
        panic!("expected a denial, got {:?}", err.error);
    };
    assert_eq!(
        grant.as_deref(),
        Some("--grant Issues.uses=<a larger budget>")
    );
    let limit = limit.expect("the limit, as data");
    assert_eq!((limit.limit, limit.set_by), ("budget", "operator"));
    // Under it, the program runs; and the budget holds beside the narrowing.
    assert!(run_under(&issues(body), &["Issues.uses=3"]).is_ok());
    assert!(run_under(&issues("issues.list(\"satchel/other\")"), budget).is_err());
    // A budget alone mints the capability as a narrowing does.
    assert!(run_under(&issues("issues.list(\"a/b\")"), &["Issues.uses=1"]).is_ok());
    // A budget for a capability the entry point does not take stops the run before it
    // starts; one that is not a count is refused when the flag is read.
    let src = format!("module m\n{ISSUES}\nfn main() -> Int {{ 1 }}");
    let err = run_under(&src, &["Issues.uses=2"]).expect_err("nothing to meter");
    let EvalError::NarrowsNothing { grant, why, .. } = err.error else {
        panic!("expected a narrowing of nothing, got {:?}", err.error);
    };
    assert_eq!(
        (grant.as_str(), why.as_str()),
        ("Issues.uses=2", "`main` takes no `Issues`")
    );
    assert!(Grants::parse(&["Issues.uses=many"]).is_err());
}

#[test]
fn a_grant_that_narrows_nothing_stops_the_run_before_it_starts() {
    let unstarted = |grant: &str| {
        let src = issues("io.print(\"started\")\nissues.list(\"satchel/wyrd\")");
        let err = run_under(&src, &[grant]).expect_err(grant);
        assert!(err.output.is_empty(), "{grant}: the program never started");
        err.error
    };
    // A parameter no operation has: the nearest one is offered.
    assert_eq!(
        unstarted("Issues.rep=satchel/wyrd"),
        EvalError::NarrowsNothing {
            grant: "Issues.rep=satchel/wyrd".into(),
            why: "no operation of `Issues` takes a `rep`".into(),
            fix: Some("--grant Issues.repo=satchel/wyrd".into()),
        }
    );
    // A capability the module does not declare, and a value that is not what the
    // parameter takes.
    let EvalError::NarrowsNothing { why, .. } = unstarted("Tickets.repo=satchel/wyrd") else {
        panic!("expected a narrowing of nothing");
    };
    assert_eq!(why, "this module declares no capability `Tickets`");
    let EvalError::NarrowsNothing { why, .. } = unstarted("Issues.number=seven") else {
        panic!("expected a narrowing of nothing");
    };
    assert_eq!(why, "`number` is declared `Int`, and `seven` is not one");
    // A capability the module declares and the entry point does not take.
    let src = format!("module m\n{ISSUES}\nfn main() -> Int {{ 1 }}");
    let err = run_under(&src, &["Issues.repo=satchel/wyrd"]).expect_err("nothing to narrow");
    let EvalError::NarrowsNothing { why, .. } = err.error else {
        panic!("expected a narrowing of nothing");
    };
    assert_eq!(why, "`main` takes no `Issues`");
}

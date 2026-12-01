//! Principals (§9.5): who a run acts as, what it may derive, and the two rules that
//! keep delegation one-way — a principal acts only as itself or one derived from it,
//! and only a principal's ancestors may revoke it, taking its whole subtree with it.

use std::path::{Path, PathBuf};

use wyrd_eval::{
    run_in_world, EvalError, Grants, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    NoWorld, Provenance, Run, RunConfig, RuntimeError, Value,
};
use wyrd_store::Principal;
use wyrd_syntax::parse;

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

fn config(principal: &str) -> RunConfig {
    RunConfig {
        principal: Principal::parse(principal).unwrap(),
        grants: Grants::parse(&["fs.read=data"]).unwrap(),
        ..RunConfig::default()
    }
}

fn run_as(principal: &str, src: &str, host: &mut (dyn Host + Send)) -> Result<Run, RuntimeError> {
    let parsed = parse(&format!("module principals\n{src}"));
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    run_in_world(&parsed.module, "main", config(principal), host)
}

fn value(src: &str) -> Value {
    run_as("human:satchel", src, &mut NoWorld)
        .expect("the run succeeds")
        .value
}

fn refusal(src: &str) -> String {
    match run_as("human:satchel", src, &mut NoWorld) {
        Err(RuntimeError {
            error: EvalError::PrincipalRefused(why),
            ..
        }) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_run_acts_as_the_principal_it_was_given() {
    let src = "fn main(me: Principal) { [me.chain(), me.kind(), me.name()] }";
    assert_eq!(
        value(src).to_string(),
        r#"["human:satchel", "human", "satchel"]"#
    );
    // Without one, it is the operator who ran it.
    let parsed = parse("module principals\nfn main(me: Principal) { me.chain() }");
    let run = run_in_world(&parsed.module, "main", RunConfig::default(), &mut NoWorld).unwrap();
    assert_eq!(run.value, Value::str("human:operator"));
}

#[test]
fn a_derived_principal_carries_its_lineage() {
    let src = r#"
fn main(me: Principal) {
    let model = me.derive("agent:patchbot").derive("model:claude-x@2026-05")
    [model.chain(), model.kind(), model.name(), model.version().unwrap_or("none")]
}"#;
    assert_eq!(
        value(src).to_string(),
        r#"["human:satchel/agent:patchbot/model:claude-x@2026-05", "model", "claude-x", "2026-05"]"#
    );
    // The id is the one the lineage derives, wherever it is computed.
    let src = r#"fn main(me: Principal) { me.derive("agent:patchbot").id() }"#;
    let expected = Principal::parse("human:satchel/agent:patchbot")
        .unwrap()
        .id();
    assert_eq!(value(src), Value::str(expected.to_hex()));
}

#[test]
fn a_malformed_principal_is_named() {
    let src = r#"fn main(me: Principal) { me.derive("bot:x") }"#;
    let failure = run_as("human:satchel", src, &mut NoWorld).unwrap_err();
    assert!(
        failure
            .error
            .to_string()
            .contains("`bot` is not a kind of principal"),
        "{failure}"
    );
}

#[test]
fn a_principal_acts_as_itself_or_one_derived_from_it_and_never_wider() {
    let narrowing = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    as me { as bot { as bot.derive("model:m@1") { "deepest" } } }
}"#;
    assert_eq!(value(narrowing), Value::str("deepest"));

    let back_up = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    as bot { as me { "the agent acting as the person it acts for" } }
}"#;
    let why = refusal(back_up);
    assert!(
        why.contains("code acting as `human:satchel/agent:patchbot` cannot act as `human:satchel`"),
        "{why}"
    );

    let sideways = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    let other = me.derive("agent:other")
    as bot { as other { "a sibling" } }
}"#;
    assert!(refusal(sideways).contains("cannot act as `human:satchel/agent:other`"));
}

#[test]
fn only_an_ancestor_revokes_and_revoking_takes_the_subtree() {
    let src = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    let model = bot.derive("model:m@1")
    bot.revoke()
    [bot.is_revoked(), model.is_revoked(), me.is_revoked()]
}"#;
    assert_eq!(value(src).to_string(), "[true, true, false]");

    let then_act = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    let model = bot.derive("model:m@1")
    bot.revoke()
    as model { "too late" }
}"#;
    let why = refusal(then_act);
    assert!(
        why.contains("cannot act: `human:satchel/agent:patchbot` was revoked"),
        "{why}"
    );

    // Nobody revokes themselves or those above them.
    let itself = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    as bot { bot.revoke() }
}"#;
    assert!(refusal(itself).contains("can revoke only a principal derived from it"));
    let upward = r#"
fn main(me: Principal) {
    let bot = me.derive("agent:patchbot")
    as bot { me.revoke() }
}"#;
    assert!(refusal(upward).contains("`human:satchel` is not"));
    assert!(refusal("fn main(me: Principal) { me.revoke() }").contains("can revoke only"));
}

#[test]
fn every_interaction_is_told_who_it_is_done_as() {
    let src = r#"
fn main(me: Principal, fs: Fs) uses { io.fs.read } {
    let bot = me.derive("agent:patchbot")
    let mine = fs.read("data/a.txt")
    as bot { fs.read("data/b.txt") }
}"#;
    let mut desk = Desk::default();
    run_as("human:satchel", src, &mut desk).expect("the run succeeds");
    let who: Vec<(&str, &str, &str)> = desk
        .told
        .iter()
        .map(|p| {
            (
                p.operation.as_str(),
                p.target.as_str(),
                p.principal.as_str(),
            )
        })
        .collect();
    assert_eq!(
        who,
        [
            ("grant", "fs.read=data", "human:satchel"),
            ("Fs.read", "data/a.txt", "human:satchel"),
            ("Fs.read", "data/b.txt", "human:satchel/agent:patchbot"),
            // And, once the run is over, its end: what ran after the last interaction.
            ("end", "", "human:satchel"),
        ]
    );
}

#[test]
fn every_principal_method_answers() {
    for method in wyrd_check::prelude::METHODS
        .iter()
        .filter(|m| m.receiver == wyrd_check::prelude::Receiver::Principal)
    {
        let call = match method.name {
            "derive" => "me.derive(\"agent:a\").derive(\"agent:b\")".to_string(),
            "revoke" => "me.derive(\"agent:a\").revoke()".to_string(),
            name => format!("me.{name}()"),
        };
        let src = format!("fn main(me: Principal) {{ {call} }}");
        let run = run_as("human:satchel", &src, &mut NoWorld);
        assert!(run.is_ok(), "{}: {run:?}", method.name);
    }
}

#[test]
fn a_principal_reports_as_its_chain_and_id() {
    let run = run_as(
        "human:satchel",
        "fn main(me: Principal) { me }",
        &mut NoWorld,
    )
    .unwrap();
    let json = serde_json::to_value(&run.value).unwrap();
    assert_eq!(json["kind"], "principal");
    assert_eq!(json["chain"], "human:satchel");
    assert_eq!(
        json["id"],
        Principal::parse("human:satchel").unwrap().id().to_hex()
    );
}

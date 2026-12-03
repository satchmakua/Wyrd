//! Flows in policy (M34, ADR-0043), end to end against the built binary: a policy's
//! `deny flow` rules read to a canonical form and a hash; a run holds them at every
//! sink, before the clearances, for the principal acting; what a rule denies is refused
//! whatever was cleared, with the declassifying edit as its repair where the code holds
//! a `Declassify`; the rules are on the record with the run's policies, and a replay
//! and a preview are held to them again; and `wyrd audit` says what each rule bears on.
//!
//! The server here is a stand-in on a loopback port. Nothing reaches a real service.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("out/reports")).expect("create the sandbox");
    dir
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run wyrd")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| {
        panic!(
            "{why}: {}{}",
            stdout(out),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// `args`, then `more`.
fn with<'a>(args: &[&'a str], more: &[&'a str]) -> Vec<&'a str> {
    let mut all = args.to_vec();
    all.extend(more);
    all
}

/// A note whose body is internal, written where `WHERE` says. Its id carries no label.
const NOTES: &str = r#"module notes

struct Note { id: Str, body: Str @ {internal} }

fn main(fs: Fs) -> Str uses { io.fs.write, env } {
    let note = Note { id: "n1", body: "the plan" }
    fs.write("out/ids.txt", note.id)?
    fs.write(env.get("WHERE").unwrap(), note.body)?
    "written"
}
"#;

const STAYS_HOME: &str = "policy InternalStaysHome {\n    \
    deny flow {internal} to fs except [\"fs:out/reports\"]\n}\n";

/// What every run of `NOTES` here is given: the grant, the clearance for all of `out`,
/// the principal, and the policy file.
const HELD: [&str; 9] = [
    "--grant",
    "fs=.",
    "--clear",
    "internal=fs:out",
    "--as",
    "human:satchel",
    "--policy",
    "policy.wyp",
    "--no-ledger",
];

#[test]
fn a_flow_rule_refuses_a_cleared_write_and_lets_its_exception_go() {
    let dir = sandbox("flows-write");
    fs::write(dir.join("notes.wy"), NOTES).unwrap();
    fs::write(dir.join("policy.wyp"), STAYS_HOME).unwrap();
    let run = |how: &[&'static str], at: &'static str| {
        let to = ["--env", at];
        wyrd(&dir, &with(&with(how, &HELD), &to))
    };

    // Cleared for all of `out`, and the policy lets it go only beneath `out/reports`.
    let out = run(&["--json", "run", "notes.wy"], "WHERE=out/plan.txt");
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["code"], "W7006", "{report}");
    let denied = &report["denied"];
    assert_eq!(denied["operation"], "Fs.write");
    assert_eq!(denied["labels"], json!(["internal"]));
    assert_eq!(denied["place"], "fs:out/plan.txt");
    assert_eq!(denied["policy"], "InternalStaysHome");
    // The whole hash, so that it finds the policy in the report's own list.
    let hash = denied["hash"].as_str().unwrap();
    assert_eq!(hash.len(), 64, "{report}");
    assert_eq!(
        report["policies"],
        json!([{ "name": "InternalStaysHome", "hash": hash }])
    );
    assert_eq!(
        denied["rule"],
        "deny flow {internal} to fs except [\"fs:out/reports\"]"
    );
    assert_eq!(denied["principal"], "human:satchel");
    // No flag lets it go, and this code holds no `Declassify`: there is no repair.
    assert!(report.get("flow").is_none(), "{report}");
    assert!(report.get("repair").is_none(), "{report}");
    // What carried no label was written; the note was not.
    assert_eq!(fs::read_to_string(dir.join("out/ids.txt")).unwrap(), "n1");
    assert!(!dir.join("out/plan.txt").exists());

    // The message names the policy by the first twelve characters of its hash.
    let text = stdout(&run(&["run", "notes.wy"], "WHERE=out/plan.txt"));
    let said = format!(
        "runtime error[W7006]: `Fs.write` would send data labeled `internal` to \
         `fs:out/plan.txt`, and policy `InternalStaysHome` ({}) denies that to \
         `human:satchel`: `deny flow {{internal}} to fs except [\"fs:out/reports\"]`; no \
         clearance lets it go there, and the remedy is a declassification, or a change to \
         the code or to the policy",
        &hash[..12]
    );
    assert!(text.contains(&said), "{text}");
    assert!(!text.contains("repair:"), "{text}");

    // Beneath the place the rule excepts, it is written.
    let out = run(&["run", "notes.wy"], "WHERE=out/reports/plan.txt");
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(
        fs::read_to_string(dir.join("out/reports/plan.txt")).unwrap(),
        "the plan"
    );
    // An exception is held to where a path really is: one that leaves by `..` is not in it.
    let out = run(
        &["--json", "run", "notes.wy"],
        "WHERE=out/reports/../plan.txt",
    );
    assert_eq!(json_of(&out)["code"], "W7006", "{}", stdout(&out));
    assert!(!dir.join("out/plan.txt").exists());
}

/// The paths a recorded run resolved for its labels before it started, in order.
fn resolved_for_labels(dir: &Path, policy: &str, more: &[&str]) -> Vec<String> {
    fs::write(dir.join("policy.wyp"), policy).unwrap();
    let given = ["--env", "WHERE=out/reports/plan.txt", "--record", "run.wyj"];
    let args = with(&with(&with(&["run", "notes.wy"], &HELD), &given), more);
    let out = wyrd(dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    let replayed = wyrd(dir, &["replay", "run.wyj"]);
    assert!(
        stdout(&replayed).contains(": the same "),
        "{}",
        stdout(&replayed)
    );
    let shown = json_of(&wyrd(dir, &["--json", "journal", "show", "run.wyj"]));
    let events = shown["events"].as_array().unwrap();
    events
        .iter()
        .filter(|event| event["provenance"]["operation"] == "labels")
        .map(|event| event["provenance"]["target"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_path_a_rule_excepts_is_resolved_as_the_run_starts_once_and_on_the_record() {
    let dir = sandbox("flows-record");
    fs::write(dir.join("notes.wy"), NOTES).unwrap();
    // Held to where a path really is, an exception's path is resolved with the
    // clearances' as the run starts, and the record holds a replay to the answer.
    assert_eq!(
        resolved_for_labels(&dir, STAYS_HOME, &[]),
        ["out", "out/reports"]
    );
    // A path a clearance names too is resolved once.
    let cleared = ["--clear", "internal=fs:out/reports"];
    assert_eq!(
        resolved_for_labels(&dir, STAYS_HOME, &cleared),
        ["out", "out/reports"]
    );
    // A run no rule excepts a path for resolves what it did before there were flow
    // rules: its record is the same.
    let no_path = "policy P { deny flow {internal} to net except [\"net:example.com\"] }";
    assert_eq!(resolved_for_labels(&dir, no_path, &[]), ["out"]);
}

#[test]
fn an_exception_is_not_a_clearance_and_a_rule_over_another_label_refuses_nothing() {
    let dir = sandbox("flows-except");
    fs::write(dir.join("notes.wy"), NOTES).unwrap();
    fs::write(dir.join("policy.wyp"), STAYS_HOME).unwrap();
    let base = [
        "--json",
        "run",
        "notes.wy",
        "--grant",
        "fs=.",
        "--policy",
        "policy.wyp",
        "--no-ledger",
        "--env",
    ];
    // The rule lets the note go beneath `out/reports`; nothing clears it for there.
    let out = wyrd(&dir, &with(&base, &["WHERE=out/reports/plan.txt"]));
    let report = json_of(&out);
    assert_eq!(report["code"], "W8001", "{report}");
    assert_eq!(
        report["repair"]["flag"],
        "--clear internal=fs:out/reports/plan.txt"
    );
    assert!(report.get("denied").is_none(), "{report}");
    // Where the rule denies, the policy speaks first: no flag is offered that it would
    // then refuse.
    let report = json_of(&wyrd(&dir, &with(&base, &["WHERE=out/plan.txt"])));
    assert_eq!(report["code"], "W7006", "{report}");
    assert!(report.get("repair").is_none(), "{report}");

    // A rule over a label the note does not carry, and one for another kind of sink.
    fs::write(
        dir.join("policy.wyp"),
        "policy Other {\n    deny flow {pii}\n    deny flow {internal} to net\n    \
         deny flow to model\n}\n",
    )
    .unwrap();
    let cleared = ["WHERE=out/plan.txt", "--clear", "internal=fs:out"];
    let out = wyrd(&dir, &with(&base, &cleared));
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(
        fs::read_to_string(dir.join("out/plan.txt")).unwrap(),
        "the plan"
    );
}

/// One request the server was sent.
#[derive(Clone, Debug)]
struct Sent {
    path: String,
    body: String,
}

/// A stand-in for a web service and a model service: `/redirect` sends a request on to
/// `localhost`, `POST /v1/messages` answers as a model would, and anything else is taken.
struct Server {
    port: u16,
    sent: Arc<Mutex<Vec<Sent>>>,
}

const MODEL: &str = "anthropic/test-model";

impl Server {
    fn sent(&self) -> Vec<Sent> {
        self.sent
            .lock()
            .expect("no test panicked holding it")
            .clone()
    }

    /// What a run needs to reach this server by both of its names and to ask it as a
    /// model, with `private` cleared for every place it can send to.
    fn given(&self) -> Vec<String> {
        let base = format!("http://127.0.0.1:{}", self.port);
        [
            "--grant",
            &format!("net=127.0.0.1:{}", self.port),
            "--grant",
            &format!("net=localhost:{}", self.port),
            "--grant",
            &format!("model={MODEL}"),
            "--grant",
            &format!("model.endpoint=anthropic={base}/v1/messages"),
            "--env",
            &format!("BASE={base}"),
            "--clear",
            "private=net:127.0.0.1",
            "--clear",
            "private=net:localhost",
            "--clear",
            &format!("private=model:{MODEL}"),
            "--policy",
            "policy.wyp",
            "--no-ledger",
        ]
        .iter()
        .map(ToString::to_string)
        .collect()
    }
}

fn serve() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let port = listener.local_addr().expect("a local address").port();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some((path, body)) = read_request(&mut stream) else {
                continue;
            };
            seen.lock()
                .expect("no test panicked holding it")
                .push(Sent {
                    path: path.clone(),
                    body: body.clone(),
                });
            let (status, extra, reply) = match path.as_str() {
                "/redirect" => (
                    "307 Temporary Redirect",
                    format!("Location: http://localhost:{port}/post\r\n"),
                    String::new(),
                ),
                "/v1/messages" => {
                    let reply = json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "text", "text": "noted" }],
                        "stop_reason": "end_turn",
                        "usage": { "input_tokens": 10, "output_tokens": 5 },
                    });
                    ("200 OK", String::new(), reply.to_string())
                }
                _ => ("201 Created", String::new(), "taken".to_string()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Server { port, sent }
}

/// Read one request: its path, and as much body as `Content-Length` says.
fn read_request(stream: &mut TcpStream) -> Option<(String, String)> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if bytes.len() >= end + 4 + length {
            let path = head.lines().next()?.split(' ').nth(1)?.to_string();
            let body = String::from_utf8_lossy(&bytes[end + 4..end + 4 + length]).into_owned();
            return Some((path, body));
        }
    }
}

/// A private note, sent as `HOW` says: posted, posted to a redirect, or given to a
/// model. Anything else posts what carries no label.
const SEND: &str = r#"module send

struct Note { body: Str @ {private} }

fn main(net: Net, model: Model) -> Str uses { io.net, io.model, env } {
    let base = env.get("BASE").unwrap()
    let note = Note { body: "the private plan" }
    let how = env.get("HOW").unwrap()
    if how == "post" {
        return net.post(base ++ "/post", note.body)?.body
    }
    if how == "redirect" {
        return net.post(base ++ "/redirect", note.body)?.body
    }
    if how == "model" {
        return model.complete(note.body)?
    }
    net.post(base ++ "/post", "nothing private")?.body
}
"#;

#[test]
fn a_rule_is_held_at_each_request_and_again_at_a_redirect() {
    let server = serve();
    let dir = sandbox("flows-requests");
    fs::write(dir.join("send.wy"), SEND).unwrap();
    let run = |policy: &str, how: &str| {
        fs::write(dir.join("policy.wyp"), policy).unwrap();
        let given = server.given();
        let mut args = vec!["--json", "run", "send.wy"];
        args.extend(given.iter().map(String::as_str));
        let how = format!("HOW={how}");
        args.extend(["--env", how.as_str()]);
        wyrd(&dir, &args)
    };
    let denied = |out: &Output, operation: &str, place: &str| {
        assert_eq!(out.status.code(), Some(1), "{}", stdout(out));
        let report = json_of(out);
        assert_eq!(report["code"], "W7006", "{report}");
        assert_eq!(report["denied"]["operation"], operation, "{report}");
        assert_eq!(report["denied"]["place"], place, "{report}");
        assert_eq!(report["denied"]["labels"], json!(["private"]), "{report}");
    };

    // One host excepted: a post to it goes, and so does a model call, which is no request.
    let home = "policy Home { deny flow {private} to net except [\"net:127.0.0.1\"] }";
    assert!(run(home, "post").status.success());
    assert_eq!(server.sent().last().unwrap().body, "the private plan");
    assert!(run(home, "model").status.success());
    // A redirect is a request to another host, held again: cleared for it, and denied.
    let before = server.sent().len();
    denied(&run(home, "redirect"), "Net.post", "net:localhost");
    let after = server.sent();
    assert_eq!(after.len(), before + 1, "{after:?}");
    assert_eq!(after.last().unwrap().path, "/redirect");

    // A rule that names no label denies every label, and nothing is sent.
    let before = server.sent().len();
    denied(
        &run("policy NoModels { deny flow to model }", "model"),
        "Model.complete",
        &format!("model:{MODEL}"),
    );
    denied(
        &run("policy Nowhere { deny flow }", "post"),
        "Net.post",
        "net:127.0.0.1",
    );
    assert_eq!(server.sent().len(), before, "{:?}", server.sent());
    // What carries no label is no flow: no rule refuses it.
    assert!(run("policy Nowhere { deny flow }", "none").status.success());
    assert_eq!(server.sent().last().unwrap().body, "nothing private");
}

/// A person writes a note and hands the same write to an agent derived from them.
const HANDOFF: &str = r#"module handoff

struct Note { body: Str @ {internal} }

fn save(fs: Fs, path: Str, text: Str) -> Str uses { io.fs.write } {
    fs.write(path, text)?
    path
}

fn main(me: Principal, fs: Fs) -> Str uses { io.fs.write } {
    let scribe = me.derive("agent:scribe")
    let note = Note { body: "the plan" }
    save(fs, "out/mine.txt", note.body)
    as scribe {
        save(fs, "out/theirs.txt", note.body)
    }
}
"#;

#[test]
fn a_when_holds_the_rule_to_whoever_is_acting_and_the_record_holds_a_replay_to_it() {
    let dir = sandbox("flows-acting");
    fs::write(dir.join("handoff.wy"), HANDOFF).unwrap();
    fs::write(
        dir.join("policy.wyp"),
        "policy AgentsWriteNothingInternal {\n    \
         deny flow {internal} to fs when principal.kind == \"agent\"\n}\n",
    )
    .unwrap();
    let given = [
        "--grant",
        "fs=.",
        "--clear",
        "internal=fs:out",
        "--as",
        "human:satchel",
        "--policy",
        "policy.wyp",
    ];
    let recorded = with(&given, &["--record", "run.wyj"]);
    let out = wyrd(&dir, &with(&["--json", "run", "handoff.wy"], &recorded));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    // The person's own write went ahead; the agent's, inside `as scribe { … }`, did not.
    assert_eq!(report["code"], "W7006", "{report}");
    assert_eq!(report["denied"]["principal"], "human:satchel/agent:scribe");
    assert_eq!(report["denied"]["place"], "fs:out/theirs.txt");
    assert_eq!(
        fs::read_to_string(dir.join("out/mine.txt")).unwrap(),
        "the plan"
    );
    assert!(!dir.join("out/theirs.txt").exists());

    // The journal holds the policy, rule and all, and a replay is held to it again.
    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"]));
    assert_eq!(
        shown["run"]["policies"][0]["name"],
        "AgentsWriteNothingInternal"
    );
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    assert!(
        journal.contains("deny flow {internal} to fs when principal.kind == \\\"agent\\\""),
        "{journal}"
    );
    assert!(wyrd(&dir, &["journal", "verify", "run.wyj"])
        .status
        .success());
    let replayed = wyrd(&dir, &["replay", "run.wyj"]);
    assert!(
        stdout(&replayed).contains("the same"),
        "{}",
        stdout(&replayed)
    );

    // A preview stops at the same write, and performs nothing.
    fs::remove_file(dir.join("out/mine.txt")).unwrap();
    let previewed = with(&given, &["--preview", "p.wyj", "--no-ledger"]);
    let out = wyrd(&dir, &with(&["run", "handoff.wy"], &previewed));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stdout(&out).contains("W7006"), "{}", stdout(&out));
    assert!(!dir.join("out/mine.txt").exists());
    assert!(!dir.join("out/theirs.txt").exists());
}

/// A plan built from an internal note, written by code that holds a `Declassify` and
/// uses it only afterwards.
const PLAN: &str = r#"module plan

use std.labels.{declassify}

struct Note { body: Str @ {internal} }

fn main(fs: Fs, governance: Declassify) -> Str uses { declassify, io.fs.write } {
    let note = Note { body: "the plan" }
    let text = "plan: " ++ note.body
    fs.write("out/plan.txt", text)?
    declassify("done", to: {}, using: governance, reason: "it says nothing")
}
"#;

#[test]
fn the_edit_that_declassifies_at_the_sink_is_the_repair_where_the_code_holds_one() {
    let dir = sandbox("flows-repair");
    fs::write(dir.join("plan.wy"), PLAN).unwrap();
    fs::write(
        dir.join("policy.wyp"),
        "policy NoInternalFiles { deny flow {internal} to fs }\n",
    )
    .unwrap();
    let run = |how: &[&'static str], file: &'static str| {
        let given = ["--grant", "declassify=internal"];
        wyrd(&dir, &with(&with(&with(how, &[file]), &HELD), &given))
    };
    let (json, text) = (["--json", "run"], ["run"]);
    let out = run(&json, "plan.wy");
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["code"], "W7006", "{report}");
    let edit = &report["repair"];
    assert_eq!(
        edit["replacement"],
        "declassify(text, to: {}, using: governance, reason: ???)"
    );
    assert!(
        edit["description"]
            .as_str()
            .unwrap()
            .starts_with("declassify it there, by the `Declassify` this code holds"),
        "{edit}"
    );
    // The edit is the only repair: no flag, and so no second one beside it.
    assert!(report.get("declassify").is_none(), "{report}");
    assert!(report.get("flow").is_none(), "{report}");
    let (start, end) = (
        usize::try_from(edit["span"]["start"].as_u64().unwrap()).unwrap(),
        usize::try_from(edit["span"]["end"].as_u64().unwrap()).unwrap(),
    );
    assert_eq!(&PLAN[start..end], "text");
    let said = stdout(&run(&text, "plan.wy"));
    assert!(
        said.contains(
            "  --> 10:5\n  repair: declassify it there, by the `Declassify` this code holds, \
             and state why: `declassify(text, to: {}, using: governance, reason: ???)`"
        ),
        "{said}"
    );

    // Applied, the program checks, and the run stops at the hole where the reason goes.
    let mut repaired = PLAN.to_string();
    repaired.replace_range(start..end, edit["replacement"].as_str().unwrap());
    fs::write(dir.join("repaired.wy"), &repaired).unwrap();
    let out = run(&json, "repaired.wy");
    assert_eq!(json_of(&out)["code"], "W3011", "{}", stdout(&out));
    assert!(!dir.join("out/plan.txt").exists());
    // With the reason written, what is sent carries no label, and the rule lets it go.
    let stated = repaired.replace("reason: ???", "reason: \"the plan is public now\"");
    fs::write(dir.join("stated.wy"), stated).unwrap();
    let out = run(&json, "stated.wy");
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(
        fs::read_to_string(dir.join("out/plan.txt")).unwrap(),
        "plan: the plan"
    );
}

/// A person holds a `Declassify`, and an agent derived from them writes an internal
/// note where the person's own scope, capability and all, is in reach.
const DELEGATED: &str = r#"module delegated

use std.labels.{declassify}

struct Note { body: Str @ {internal} }

fn main(me: Principal, fs: Fs, governance: Declassify) -> Str uses { declassify, io.fs.write } {
    let scribe = me.derive("agent:scribe")
    let note = Note { body: "the plan" }
    as scribe {
        fs.write("out/theirs.txt", note.body)?
    }
    declassify("done", to: {}, using: governance, reason: "it says nothing")
}
"#;

#[test]
fn no_edit_is_offered_where_a_policy_denies_the_declassifying_too() {
    let dir = sandbox("flows-no-edit");
    fs::write(dir.join("delegated.wy"), DELEGATED).unwrap();
    let run = |policy: &str| {
        fs::write(dir.join("policy.wyp"), policy).unwrap();
        let given = ["--grant", "declassify=internal"];
        let out = wyrd(
            &dir,
            &with(&with(&["--json", "run", "delegated.wy"], &HELD), &given),
        );
        let report = json_of(&out);
        assert_eq!(report["code"], "W7006", "{report}");
        assert_eq!(report["denied"]["principal"], "human:satchel/agent:scribe");
        report
    };
    // The agent is denied the write, and the scope it runs in holds a `Declassify`
    // that covers the label: the edit is offered.
    let report = run("policy P { deny flow {internal} to fs }\n");
    assert_eq!(
        report["repair"]["replacement"],
        "declassify(note.body, to: {}, using: governance, reason: ???)"
    );
    // Denied the declassifying as well, the agent would only be refused in its turn by
    // the edit, so there is none.
    let report = run("policy P {\n    deny flow {internal} to fs\n    \
         deny effect declassify when principal.chain contains \"agent:scribe\"\n}\n");
    assert!(report.get("repair").is_none(), "{report}");
    assert!(!dir.join("out/theirs.txt").exists());
}

#[test]
fn a_flow_rule_reads_to_a_canonical_form_and_what_does_not_read_is_refused_with_its_repair() {
    let dir = sandbox("flows-policy");
    fs::write(
        dir.join("policy.wyp"),
        "// where labeled data may not go\npolicy Flows {\n  deny flow { pii , internal } to net\n    \
         except [ \"net:CRM.example.com\" ] when principal.kind == \"agent\"\n  deny flow\n}\n",
    )
    .unwrap();
    let out = wyrd(&dir, &["--json", "policy", "policy.wyp"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.policy.v0");
    let rules = &report["policies"][0]["rules"];
    assert_eq!(rules[0]["kind"], "deny-flow");
    assert_eq!(
        rules[0]["rule"],
        "deny flow {internal, pii} to net except [\"net:crm.example.com\"] when \
         principal.kind == \"agent\""
    );
    assert_eq!(
        rules[0]["flow"],
        json!({
            "labels": ["internal", "pii"],
            "to": "net",
            "except": ["net:crm.example.com"],
        })
    );
    // A rule that names nothing covers every label, at every kind of sink.
    assert_eq!(rules[1]["rule"], "deny flow");
    assert_eq!(
        rules[1]["flow"],
        json!({ "labels": null, "to": null, "except": [] })
    );
    // The same rules, written in canonical form: the same hash.
    fs::write(
        dir.join("again.wyp"),
        report["policies"][0]["text"].as_str().unwrap(),
    )
    .unwrap();
    let again = json_of(&wyrd(&dir, &["--json", "policy", "again.wyp"]));
    assert_eq!(again["policies"][0]["hash"], report["policies"][0]["hash"]);
    let text = stdout(&wyrd(&dir, &["policy", "policy.wyp"]));
    assert!(
        text.contains(
            "held at every sink it covers, before the clearances, for data carrying a label \
             it denies, for the principal acting"
        ),
        "{text}"
    );

    // What does not read is refused, with the edit that makes it read, and no run starts.
    fs::write(
        dir.join("policy.wyp"),
        "policy P { deny flow {pii} to Model }\n",
    )
    .unwrap();
    let out = wyrd(&dir, &["--json", "policy", "policy.wyp"]);
    assert_eq!(out.status.code(), Some(1));
    let found = &json_of(&out)["diagnostics"][0];
    assert_eq!(found["code"], "W7001");
    assert_eq!(found["repair"]["replacement"], "model");
    fs::write(dir.join("notes.wy"), NOTES).unwrap();
    let out = wyrd(
        &dir,
        &with(
            &["run", "notes.wy"],
            &with(&HELD, &["--env", "WHERE=out/plan.txt"]),
        ),
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("does not check"), "{}", stdout(&out));
    assert!(!dir.join("out/ids.txt").exists());
}

/// A person's name goes to a model, and their team to a file.
const PEOPLE: &str = r#"module people

struct Person { name: Str @ {pii}, team: Str @ {internal} }

fn summarize(model: Model, person: Person) -> Str uses { io.model } {
    model.complete(person.name)?
}

fn save(fs: Fs, person: Person) -> Str uses { io.fs.write } {
    fs.write("out/team.txt", person.team)?
    "saved"
}

fn main(fs: Fs, model: Model) -> Str uses { io.fs.write, io.model } {
    let person = Person { name: "Ada", team: "tools" }
    save(fs, person)
    summarize(model, person)
}
"#;

const PEOPLE_POLICY: &str = "policy NoPiiToModels {\n    deny flow {pii, pi} to model\n}\n\n\
    policy InternalStaysHome {\n    deny flow {internal} to fs except [\"fs:out/reports\"]\n    \
    deny flow to fs when principal.kind == \"agent\"\n}\n";

/// The audit of `PEOPLE` as `who`, under the grants a run of it needs, with `more`.
fn audit(dir: &Path, json: bool, who: &str, more: &[&str]) -> Output {
    let mut args = if json { vec!["--json"] } else { Vec::new() };
    args.extend([
        "audit",
        "people.wy",
        "--grant",
        "fs.write=out",
        "--grant",
        "model=anthropic/claude-opus-5-5",
        "--as",
        who,
    ]);
    args.extend(more);
    wyrd(dir, &args)
}

const HUMAN: &str = "human:satchel";

#[test]
fn an_audit_says_what_each_flow_rule_bears_on() {
    let dir = sandbox("flows-audit");
    fs::write(dir.join("people.wy"), PEOPLE).unwrap();
    fs::write(dir.join("policy.wyp"), PEOPLE_POLICY).unwrap();
    let held = ["--policy", "policy.wyp", "--clear", "internal=fs:out"];
    let out = audit(&dir, true, HUMAN, &held);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.audit.v0");
    // A flow rule refuses no run before it starts.
    assert_eq!(report["status"], "audited");
    let rules = report["policies"].as_array().unwrap();
    assert_eq!(rules.len(), 3);

    let models = &rules[0];
    assert_eq!(models["policy"], "NoPiiToModels");
    assert_eq!(models["bears"], "refuses-flows");
    assert_eq!(models["flow"]["labels"], json!(["pi", "pii"]));
    assert_eq!(models["flow"]["to"], "model");
    // A label the rule names that nothing here declares.
    assert_eq!(models["flow"]["undeclared"], json!(["pi"]));
    assert_eq!(
        models["flow"]["places"],
        json!([{ "place": "model:anthropic/claude-opus-5-5", "denied": "yes", "except": [] }])
    );
    let seen = &models["flow"]["seen"];
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert_eq!(seen[0]["definition"], "summarize");
    assert_eq!(seen[0]["operation"], "complete");
    assert_eq!(seen[0]["labels"], json!(["pii"]));

    let files = &rules[1];
    assert_eq!(files["bears"], "refuses-flows");
    assert_eq!(
        files["flow"]["places"],
        json!([{ "place": "fs:out", "denied": "in-part", "except": ["fs:out/reports"] }])
    );
    assert_eq!(files["flow"]["seen"][0]["definition"], "save");
    assert_eq!(files["flow"]["applies"], true);
    // A rule for agents: this run's principal is a person, so it denies nothing here.
    assert_eq!(rules[2]["bears"], "does-not-apply");
    assert_eq!(rules[2]["flow"]["applies"], false);
    assert_eq!(rules[2]["flow"]["labels"], Value::Null);

    // Each label, at each place the grants let it be sent: who denies it there.
    let by_label = report["labels"]["by_label"].as_array().unwrap();
    let place = |label: &str, place: &str| -> Value {
        let of = by_label.iter().find(|l| l["label"] == label).unwrap();
        let places = of["places"].as_array().unwrap();
        places.iter().find(|p| p["place"] == place).unwrap().clone()
    };
    let pii = place("pii", "model:anthropic/claude-opus-5-5");
    assert_eq!(pii["cleared"], "no");
    assert_eq!(pii["denied_by"][0]["policy"], "NoPiiToModels");
    assert_eq!(pii["denied_by"][0]["denied"], "yes");
    // No flag is offered where the policy denies the whole place.
    assert_eq!(pii["flag"], Value::Null);
    let internal = place("internal", "fs:out");
    assert_eq!(internal["cleared"], "yes");
    assert_eq!(internal["denied_by"][0]["denied"], "in-part");
    assert_eq!(
        internal["denied_by"][0]["except"],
        json!(["fs:out/reports"])
    );
    // Nothing denies `internal` to the model, so the flag that clears it is offered.
    let internal = place("internal", "model:anthropic/claude-opus-5-5");
    assert!(internal.get("denied_by").is_none(), "{internal}");
    assert_eq!(
        internal["flag"],
        "--clear internal=model:anthropic/claude-opus-5-5"
    );
}

#[test]
fn an_audit_reads_as_text_and_one_held_to_no_flow_rule_is_what_it_was() {
    let dir = sandbox("flows-audit-text");
    fs::write(dir.join("people.wy"), PEOPLE).unwrap();
    fs::write(dir.join("policy.wyp"), PEOPLE_POLICY).unwrap();
    let held = ["--policy", "policy.wyp", "--clear", "internal=fs:out"];
    let text = stdout(&audit(&dir, false, HUMAN, &held));
    for line in [
        "    deny flow {pi, pii} to model\n      held at each sink it covers: data carrying a \
         label it denies is not sent",
        "      `pi` is named by no field, bound, declassification, or `--label` here",
        "      model:anthropic/claude-opus-5-5: denied\n",
        "      fs:out: denied, but for fs:out/reports",
        "      the checker sees `{pii}` arrive at Model.complete in summarize",
        "a run that sends it where the rule denies is refused (W7006)",
        "model:anthropic/claude-opus-5-5: not cleared\n",
        "model:anthropic/claude-opus-5-5: denied by policy `NoPiiToModels` (`deny flow {pi, pii} \
         to model`): no clearance lets it go there, and a run refuses it (W7006)",
        "fs:out: denied by policy `InternalStaysHome` (`deny flow {internal} to fs except \
         [\"fs:out/reports\"]`), but for fs:out/reports",
    ] {
        assert!(text.contains(line), "missing `{line}` in:\n{text}");
    }

    // A rule its `when` leaves out for a person says nothing of places in their audit.
    assert!(
        !text.contains("deny flow to fs when principal.kind == \"agent\"`"),
        "{text}"
    );

    // An agent's audit: the rule for agents now bears, on every file the grants allow,
    // and no flag is offered for a label there.
    let report = json_of(&audit(&dir, true, "agent:reeve", &held));
    let agents = &report["policies"][2];
    assert_eq!(agents["bears"], "refuses-flows");
    assert_eq!(agents["flow"]["applies"], true);
    assert_eq!(
        agents["flow"]["places"],
        json!([{ "place": "fs:out", "denied": "yes", "except": [] }])
    );
    let internal = &report["labels"]["by_label"][0];
    assert_eq!(internal["label"], "internal");
    let at_out = &internal["places"][0];
    assert_eq!(at_out["denied_by"].as_array().unwrap().len(), 2, "{at_out}");
    assert_eq!(at_out["flag"], Value::Null);

    // Held to no policy, nothing of flows is said: no `denied_by`, and each flag offered.
    let plain = json_of(&audit(&dir, true, HUMAN, &[]));
    assert_eq!(plain["policies"], json!([]));
    let text = plain.to_string();
    assert!(!text.contains("denied_by"), "{text}");
    assert!(!text.contains("\"flow\""), "{text}");
    let pii = &plain["labels"]["by_label"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["label"] == "pii")
        .unwrap()["places"];
    assert_eq!(
        pii[1]["flag"],
        "--clear pii=model:anthropic/claude-opus-5-5"
    );
}

#[test]
fn the_example_flow_rules_do_what_their_header_says() {
    let dir = sandbox("flows-example");
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "examples/labels.wy",
        "examples/flows.wyp",
        "examples/data/sites.txt",
    ] {
        fs::copy(repo.join(file), dir.join(file)).unwrap();
    }
    // `wyrd policy examples/flows.wyp`: three policies, four rules, each a flow rule.
    let report = json_of(&wyrd(&dir, &["--json", "policy", "examples/flows.wyp"]));
    let policies = report["policies"].as_array().unwrap();
    let names: Vec<&str> = policies
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["NoPiiToModels", "InternalStaysHome", "AgentsSendHome"]
    );
    let rules = policies.iter().flat_map(|p| p["rules"].as_array().unwrap());
    assert_eq!(rules.clone().count(), 4);
    assert!(rules.clone().all(|rule| rule["kind"] == "deny-flow"));

    let given = [
        "examples/labels.wy",
        "--grant",
        "fs.read=examples/data",
        "--grant",
        "fs.write=out",
        "--clear",
        "internal=fs:out",
        "--policy",
        "examples/flows.wyp",
    ];
    // The audit: `internal` is cleared for `fs:out`, and denied there but for the reports.
    let audited = json_of(&wyrd(&dir, &with(&["--json", "audit"], &given)));
    assert_eq!(audited["status"], "audited");
    let at_out = &audited["labels"]["by_label"][0]["places"][0];
    assert_eq!(at_out["place"], "fs:out");
    assert_eq!(at_out["cleared"], "yes");
    assert_eq!(at_out["denied_by"][0]["policy"], "InternalStaysHome");
    assert_eq!(at_out["denied_by"][0]["denied"], "in-part");
    assert_eq!(at_out["denied_by"][0]["except"], json!(["fs:out/reports"]));

    // The run: the ids are written, and the names are refused.
    let run = with(&with(&["--json", "run"], &given), &["--no-ledger"]);
    let report = json_of(&wyrd(&dir, &run));
    assert_eq!(report["code"], "W7006", "{report}");
    assert_eq!(report["denied"]["policy"], "InternalStaysHome");
    assert_eq!(report["denied"]["place"], "fs:out/site-names.txt");
    assert!(dir.join("out/site-ids.txt").exists());
    assert!(!dir.join("out/site-names.txt").exists());
}

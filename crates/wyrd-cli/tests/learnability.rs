//! M13's loop, end to end against a scripted model on a loopback port: the harness
//! (`bench/learnability.wy`) run by the built binary, every way a round can go, the
//! budget, a credential the program never sees, and a journal that replays to the same
//! report. The real measurement is the same program pointed at a real model.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

const KEY: &str = "test-key-not-a-secret";

fn wyrd(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wyrd"));
    command.current_dir(dir);
    command
}

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bench/results")).expect("create the sandbox");
    dir
}

fn repo_file(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .expect("a file of the repository")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// An answer: its status, any extra header lines, and its body.
type Reply = (u16, &'static str, String);

/// How the scripted model answers one task, by how many requests it has had for it.
type Script = Box<dyn Fn(usize) -> Reply + Send + Sync>;

/// A Messages-shaped answer whose text is `text`, stopped for `stop_reason`.
fn answer(text: &str, stop_reason: &str) -> Reply {
    let body = json!({
        "type": "message",
        "role": "assistant",
        "content": [
            {"type": "thinking", "thinking": "", "signature": "sig"},
            {"type": "text", "text": text},
        ],
        "model": "scripted-model",
        "stop_reason": stop_reason,
        "usage": {"input_tokens": 1000, "output_tokens": 250},
    });
    (200, "", body.to_string())
}

fn message(text: &str) -> Reply {
    answer(text, "end_turn")
}

/// An answer that ran into the output limit.
fn cut_off(text: &str) -> Reply {
    answer(text, "max_tokens")
}

fn busy(extra: &'static str) -> Reply {
    let body = json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}});
    (529, extra, body.to_string())
}

fn program(source: &str) -> Reply {
    message(&format!("Here it is.\n\n```wyrd\n{source}\n```\n"))
}

/// A model on a loopback port. Each request is matched to a task by the program in its
/// first message, and answered by that task's script; a request without the right key
/// is refused as the real service would.
struct Model {
    authority: String,
    keys_seen: Arc<Mutex<Vec<Option<String>>>>,
    /// Every request body, in the order it came.
    bodies: Arc<Mutex<Vec<String>>>,
}

fn serve(scripts: Vec<(String, Script)>) -> Model {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().unwrap().to_string();
    let keys_seen = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&keys_seen);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&bodies);
    std::thread::spawn(move || {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some((head, body)) = read_request(&mut stream) else {
                continue;
            };
            let key = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("x-api-key"))
                .map(|(_, value)| value.trim().to_string());
            seen.lock().unwrap().push(key.clone());
            kept.lock().unwrap().push(body.clone());
            let (status, extra, reply) = if key.as_deref() == Some(KEY) {
                let request: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let first = request["messages"][0]["content"].as_str().unwrap_or("");
                match scripts
                    .iter()
                    .find(|(source, _)| first.contains(source.trim()))
                {
                    Some((source, script)) => {
                        let count = counts.entry(source.clone()).or_insert(0);
                        *count += 1;
                        script(*count)
                    }
                    None => message("I do not know this task."),
                }
            } else {
                let error = json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}});
                (401, "", error.to_string())
            };
            let head = format!(
                "HTTP/1.1 {status} X\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Model {
        authority,
        keys_seen,
        bodies,
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String)> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if bytes.len() >= end + 4 + length {
                let body = String::from_utf8_lossy(&bytes[end + 4..end + 4 + length]).into_owned();
                return Some((text[..end].to_string(), body));
            }
        }
    }
}

const SUM: &str =
    "module task\n\nfn sum_to(n: Int) -> Int = ???\n\nfn main() -> Int {\n    sum_to(4)\n}\n";
const SUM_DONE: &str = "module task\n\nfn sum_to(n: Int) -> Int {\n    var total = 0\n    for i in range(1, n + 1) {\n        total += i\n    }\n    total\n}\n\nfn main() -> Int {\n    sum_to(4)\n}";
const TWICE: &str =
    "module task\n\nfn twice(n: Int) -> Int = ???\n\nfn main() -> Int {\n    twice(21)\n}\n";
const TWICE_DONE: &str = "module task\n\nfn twice(n: Int) -> Int {\n    n * 2\n}\n\nfn main() -> Int {\n    twice(21)\n}";
const NEG: &str =
    "module task\n\nfn neg(n: Int) -> Int = ???\n\nfn main() -> Int {\n    neg(5)\n}\n";
const SQUARE: &str =
    "module task\n\nfn square(n: Int) -> Int = ???\n\nfn main() -> Int {\n    square(3)\n}\n";
const BROKEN: &str = "module task\nfn main() {\n    let total = 0\n    total = 1\n}";

/// The suite, the harness, and a configuration pointing at `model`, in `dir`.
fn project(dir: &Path, model: &Model, budget: i64, rounds: i64) {
    let author = |name: &str, source: &str, spec: &str, expected: &str| json!({"name": name, "kind": "author", "category": "authoring", "spec": spec, "source": source, "expected": expected});
    let suite = json!({
        "schema": "wyrd.learnability.tasks.v0",
        "tasks": [
            author("first-try", SUM, "`sum_to(n)` returns 1 + 2 + ... + n.", "10"),
            author("second-try", TWICE, "`twice(n)` returns n doubled.", "42"),
            {"name": "never", "kind": "repair", "category": "bindings", "source": BROKEN},
            author("overloaded", NEG, "`neg(n)` returns -n.", "-5"),
            author("garbled", SQUARE, "`square(n)` returns n * n.", "9"),
        ],
    });
    fs::write(
        dir.join("bench/tasks.json"),
        serde_json::to_string_pretty(&suite).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("bench/learnability.wy"),
        repo_file("bench/learnability.wy"),
    )
    .unwrap();
    fs::write(
        dir.join("bench/card.md"),
        repo_file("bench/learnability-card.md"),
    )
    .unwrap();
    let config = json!({
        "endpoint": format!("http://{}/v1/messages", model.authority),
        "api_version": "2026-10-21",
        "model": "scripted",
        "effort": "medium",
        "max_tokens": 1000,
        "input_microdollars_per_token": 4,
        "output_microdollars_per_token": 20,
        "budget_microdollars": budget,
        "max_requests": 100,
        "retry_backoff_ms": 10,
        "rounds": rounds,
        "conditions": ["cold"],
        "kinds": ["repair", "author"],
        "tasks": "bench/tasks.json",
        "card": "bench/card.md",
        "out": "bench/results/run",
    });
    fs::write(dir.join("bench/config.json"), config.to_string()).unwrap();
}

/// Change the configuration `project` wrote.
fn configure(dir: &Path, change: impl FnOnce(&mut Value)) {
    let path = dir.join("bench/config.json");
    let mut config: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    change(&mut config);
    fs::write(&path, config.to_string()).unwrap();
}

fn scripts() -> Vec<(String, Script)> {
    vec![
        (SUM.to_string(), Box::new(|_| program(SUM_DONE)) as Script),
        (
            TWICE.to_string(),
            Box::new(|count| {
                if count == 1 {
                    cut_off("I would double it, starting with")
                } else {
                    program(TWICE_DONE)
                }
            }),
        ),
        (BROKEN.to_string(), Box::new(|_| program(BROKEN))),
        (
            NEG.to_string(),
            Box::new(|count| {
                if count == 1 {
                    busy("retry-after: 0\r\n")
                } else if count == 2 {
                    busy("")
                } else {
                    program("module task\n\nfn neg(n: Int) -> Int {\n    0 - n\n}\n\nfn main() -> Int {\n    neg(5)\n}")
                }
            }),
        ),
        (
            SQUARE.to_string(),
            Box::new(|_| (200, "", "this is not json".to_string())),
        ),
    ]
}

fn measure(dir: &Path, model: &Model, key: &str) -> Output {
    measuring(dir, model, key, false)
}

/// [`measure`], with the harness's functions compiled or not.
fn measuring(dir: &Path, model: &Model, key: &str, compiled: bool) -> Output {
    let mut command = wyrd(dir);
    command
        .env("TEST_MODEL_KEY", key)
        .args([
            "run",
            "bench/learnability.wy",
            "--as",
            "service:wyrdbench",
            "--real-clock",
        ])
        .args([
            "--grant",
            "fs.read=bench",
            "--grant",
            "fs.write=bench/results",
        ])
        .arg("--grant")
        .arg(format!("net={}", model.authority))
        .arg("--credential")
        .arg(format!("x-api-key@{}=TEST_MODEL_KEY", model.authority))
        .args([
            "--env",
            "LEARN_CONFIG=bench/config.json",
            "--record",
            "bench/results/run.wyj",
        ]);
    if compiled {
        command.arg("--compiled");
    }
    command.output().expect("the binary runs")
}

fn report(dir: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join("bench/results/run.json")).unwrap()).unwrap()
}

fn trial<'r>(report: &'r Value, task: &str) -> &'r Value {
    report["trials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["task"] == task)
        .unwrap_or_else(|| panic!("a trial for {task}"))
}

/// Each scripted task's trial, as its script made it go.
fn each_trial_went_its_own_way(report: &Value) {
    let first = trial(report, "first-try");
    assert_eq!(
        (first["status"].as_str(), first["rounds"].as_i64()),
        (Some("converged"), Some(1))
    );
    // Cut off at the output limit the first time: told so, counted, and it converges
    // on the second.
    let second = trial(report, "second-try");
    assert_eq!(
        (second["status"].as_str(), second["rounds"].as_i64()),
        (Some("converged"), Some(2))
    );
    assert_eq!(second["truncated"], 1);
    assert!(
        second["note"].as_str().unwrap().contains("output limit"),
        "{second}"
    );
    // Never right: every round used, then exhausted.
    let never = trial(report, "never");
    assert_eq!(never["status"], "exhausted");
    assert_eq!(never["attempts"], 5);
    assert!(never["note"].as_str().unwrap().contains("W0204"), "{never}");
    // Busy twice: waited for and retried within the round, and still a first-round
    // success.
    let busy = trial(report, "overloaded");
    assert_eq!(
        (busy["status"].as_str(), busy["rounds"].as_i64()),
        (Some("converged"), Some(1))
    );
    assert_eq!(busy["requests"], 3);
    // An answer that is not JSON is an error for that task, not for the run, and the
    // task is unfinished rather than failed.
    let garbled = trial(report, "garbled");
    assert_eq!(garbled["status"], "error");
    assert!(
        garbled["note"].as_str().unwrap().contains("not JSON"),
        "{garbled}"
    );
}

const HELPER: &str = "module task\nfn f() { g(1) }";
const HELPER_DECLARED: &str = "module task\nfn f() { g(1) }\n\nfn g(arg0: Int) = ???";
const AREA: &str =
    "module task\nfn area(w: Int, h: Int) -> Int {\n    let a = w * h\n    a = a + 0\n    a\n}";
const AREA_EMPTIED: &str = "module task\nfn area(w: Int, h: Int) -> Int = ???";
const AREA_DONE: &str =
    "module task\nfn area(w: Int, h: Int) -> Int {\n    var a = w * h\n    a = a + 0\n    a\n}";
// A signature with no body: nothing was written, so a hole empties nothing.
const BODILESS: &str = "module task\nfn pending(n: Int) -> Int";
const BODILESS_HOLE: &str = "module task\nfn pending(n: Int) -> Int = ???";
// A repair task that says what `main` returns: `+` on text, which Wyrd writes `++`.
const GREET: &str = "module task\nfn greet(name: Str) -> Str { \"hello, \" + name }\nfn main() -> Str { greet(\"ada\") }";
const GREET_WRONG: &str = "module task\nfn greet(name: Str) -> Str { \"hello \" ++ name }\nfn main() -> Str { greet(\"ada\") }";
const GREET_DONE: &str = "module task\nfn greet(name: Str) -> Str { \"hello, \" ++ name }\nfn main() -> Str { greet(\"ada\") }";
const TALLY: &str = "module task\n\nfn tally(words: List) -> Map = ???\n\nfn main() -> Map {\n    tally([\"a\", \"b\", \"a\"])\n}\n";
// A map's `insert`, reached through a parameter that declares no type: the checker
// cannot see it, and the run does.
const TALLY_INSERT: &str = "module task\n\nfn add(var counts, w) {\n    counts.insert(w, counts.get_or(w, 0) + 1)\n    counts\n}\n\nfn tally(words: List) -> Map {\n    var counts = Map.new()\n    for w in words {\n        counts = add(counts, w)\n    }\n    counts\n}\n\nfn main() -> Map {\n    tally([\"a\", \"b\", \"a\"])\n}";
const TALLY_DONE: &str = "module task\n\nfn tally(words: List) -> Map {\n    var counts = Map.new()\n    for w in words {\n        counts.set(w, counts.get_or(w, 0) + 1)\n    }\n    counts\n}\n\nfn main() -> Map {\n    tally([\"a\", \"b\", \"a\"])\n}";

/// The feedback the harness sent with the `n`th request (from 1) whose first message
/// holds `source`: the text of that request's last message.
fn feedback(model: &Model, source: &str, n: usize) -> String {
    let bodies = model.bodies.lock().unwrap();
    let request: Value = bodies
        .iter()
        .map(|body| serde_json::from_str::<Value>(body).unwrap_or(Value::Null))
        .filter(|request| {
            request["messages"][0]["content"]
                .as_str()
                .is_some_and(|first| first.contains(source.trim()))
        })
        .nth(n - 1)
        .unwrap_or_else(|| panic!("request {n} for the task"));
    let messages = request["messages"].as_array().unwrap();
    messages.last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string()
}

/// What M13.5 changed in a round: a repair may declare a hole for a definition the
/// program never had — the compiler's own repair for an undefined name — but may not
/// empty one it had; and a runtime error reaches the model as the runtime's diagnostic,
/// with the repair it names.
#[test]
fn a_new_hole_is_allowed_an_emptied_definition_is_not_and_a_runtime_error_is_a_diagnostic() {
    let dir = sandbox("learnability-rules");
    let scripts: Vec<(String, Script)> = vec![
        (HELPER.to_string(), Box::new(|_| program(HELPER_DECLARED))),
        (
            AREA.to_string(),
            Box::new(|count| program(if count == 1 { AREA_EMPTIED } else { AREA_DONE })),
        ),
        (
            TALLY.to_string(),
            Box::new(|count| program(if count == 1 { TALLY_INSERT } else { TALLY_DONE })),
        ),
        (BODILESS.to_string(), Box::new(|_| program(BODILESS_HOLE))),
        (
            GREET.to_string(),
            Box::new(|count| program(if count == 1 { GREET_WRONG } else { GREET_DONE })),
        ),
    ];
    let model = serve(scripts);
    project(&dir, &model, 19_500_000, 5);
    let suite = json!({
        "schema": "wyrd.learnability.tasks.v0",
        "tasks": [
            {"name": "undefined-helper", "kind": "repair", "category": "resolution", "source": HELPER},
            {"name": "let-reassigned", "kind": "repair", "category": "bindings", "source": AREA},
            {"name": "tally", "kind": "author", "category": "authoring", "spec": "`tally(words)` counts each word.", "source": TALLY, "expected": "{\"a\": 2, \"b\": 1}"},
            {"name": "missing-fn-body", "kind": "repair", "category": "syntax", "source": BODILESS},
            {"name": "text-plus", "kind": "repair", "category": "types", "source": GREET, "expected": "hello, ada"},
        ],
    });
    fs::write(
        dir.join("bench/tasks.json"),
        serde_json::to_string_pretty(&suite).unwrap(),
    )
    .unwrap();
    let out = measure(&dir, &model, KEY);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = report(&dir);
    let rounds = |task: &str| {
        let t = trial(&report, task);
        (
            t["status"].as_str().map(str::to_string),
            t["rounds"].as_i64(),
        )
    };

    // The helper declared as a hole converges at once.
    assert_eq!(
        rounds("undefined-helper"),
        (Some("converged".into()), Some(1))
    );

    // Emptying `area` is refused, by name, and the next answer converges.
    assert_eq!(
        rounds("let-reassigned"),
        (Some("converged".into()), Some(2))
    );
    let told = feedback(&model, AREA, 2);
    assert!(
        told.contains("These definitions were made holes (`= ???`): area."),
        "{told}"
    );

    // The runtime error went back as a diagnostic, with the repair the runtime named.
    assert_eq!(rounds("tally"), (Some("converged".into()), Some(2)));
    let told = feedback(&model, TALLY, 2);
    assert!(told.contains("The runtime's diagnostic"), "{told}");
    let diagnostic = told
        .split("```json\n")
        .nth(1)
        .and_then(|rest| rest.split("\n```").next())
        .unwrap_or_else(|| panic!("a diagnostic in {told}"));
    let diagnostic: Value = serde_json::from_str(diagnostic).expect("the diagnostic is JSON");
    assert_eq!(diagnostic[0]["code"], "W3001");
    assert_eq!(diagnostic[0]["message"], "`.insert` is not a method of Map");
    assert_eq!(diagnostic[0]["repair"]["replacement"], "set");
    assert_eq!(diagnostic[0]["line"], 4);

    // A signature with no body had nothing to keep: the hole the compiler's repair
    // writes for it converges at once.
    assert_eq!(
        rounds("missing-fn-body"),
        (Some("converged".into()), Some(1))
    );

    // A repair task that states what `main` returns says so, with the compiler's
    // diagnostic and no claim that the program checks; a program that checks but
    // returns something else is told both values.
    assert_eq!(rounds("text-plus"), (Some("converged".into()), Some(2)));
    let asked = feedback(&model, GREET, 1);
    assert!(
        asked.contains("Once it is right, `main` returns `hello, ada`."),
        "{asked}"
    );
    assert!(asked.contains("W0213"), "{asked}");
    assert!(!asked.contains("It checks, but"), "{asked}");
    let told = feedback(&model, GREET, 2);
    assert!(
        told.contains(
            "Running `main` returned `hello ada`, where it returns `hello, ada` once the program is right."
        ),
        "{told}"
    );

    // The report states its rules.
    let rules = report["rules"].as_array().expect("the rules");
    assert!(
        rules
            .iter()
            .any(|rule| rule.as_str().unwrap().contains("never had")),
        "{rules:?}"
    );
    let markdown = fs::read_to_string(dir.join("bench/results/run.md")).unwrap();
    assert!(markdown.contains("The rules:"), "{markdown}");
}

#[test]
fn every_way_a_round_can_go() {
    let dir = sandbox("learnability-rounds");
    let model = serve(scripts());
    project(&dir, &model, 19_500_000, 5);
    let out = measure(&dir, &model, KEY);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = report(&dir);
    assert_eq!(report["schema"], "wyrd.learnability.v0");
    each_trial_went_its_own_way(&report);

    let cold = &report["conditions"]["cold"];
    assert_eq!(cold["authoring"]["attempted"], 3);
    assert_eq!(cold["authoring"]["unfinished"], 1);
    assert_eq!(cold["authoring"]["converged_within_1"], 2);
    assert_eq!(cold["authoring"]["converged_within_3"], 3);
    assert_eq!(cold["wyrdbench"]["converged_within_5"], 0);
    // Tasks converged in each round, and by category.
    assert_eq!(cold["all"]["converged_in_round"], json!([2, 1, 0, 0, 0]));
    assert_eq!(
        cold["categories"]["authoring"],
        json!({"attempted": 3, "converged": 3, "unfinished": 1})
    );
    assert_eq!(
        cold["categories"]["bindings"],
        json!({"attempted": 1, "converged": 0, "unfinished": 0})
    );
    // What answered, when, and what was measured, by content.
    assert_eq!(report["answered_by"], json!(["scripted-model"]));
    let date = report["measured_on"].as_str().unwrap();
    assert!(
        date.len() == 10 && date.starts_with("20") && date.as_bytes()[4] == b'-',
        "{date}"
    );
    let suite = fs::read(dir.join("bench/tasks.json")).unwrap();
    let suite_hash = wyrd_store::ContentHash::of(&suite).to_hex();
    assert_eq!(report["suite"]["blake3"], suite_hash.as_str());
    assert_eq!(report["suite"]["tasks"], 5);
    let markdown = fs::read_to_string(dir.join("bench/results/run.md")).unwrap();
    assert!(markdown.contains(&suite_hash), "{markdown}");
    assert!(
        markdown.contains("| authoring | 3 / 3 (+1 unfinished) |"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Answers cut off at the output limit (1000 tokens): 1."),
        "{markdown}"
    );
    assert_eq!(report["truncated"], 1);
    assert!(markdown.contains("- cold: 2 · 1 · 0 · 0 · 0"), "{markdown}");
    assert!(
        report["g1"].as_str().unwrap().starts_with("missed"),
        "{}",
        report["g1"]
    );
    // Spending counts what each answered request reported, and nothing for the rest.
    let answered = report["requests"].as_i64().unwrap() - 2 - 1;
    assert_eq!(
        report["spent_microdollars"].as_i64().unwrap(),
        answered * (1000 * 4 + 250 * 20)
    );

    // Every request carried the key, and the program never had it: the journal holds
    // the variable's name and nothing of its value.
    assert!(model
        .keys_seen
        .lock()
        .unwrap()
        .iter()
        .all(|k| k.as_deref() == Some(KEY)));
    let journal = fs::read_to_string(dir.join("bench/results/run.wyj")).unwrap();
    assert!(!journal.contains(KEY), "the key is not in the journal");
    assert!(
        journal.contains("TEST_MODEL_KEY"),
        "the credential is named"
    );
    // Each wait is in the journal: what `retry-after` asked, then the doubled backoff.
    // A journal line is its link in the chain, a space, and the record.
    let waits: Vec<Value> = journal
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(_, record)| serde_json::from_str::<Value>(record).ok())
        .filter(|event| event["op"] == "sleep")
        .map(|event| event["args"]["ms"].clone())
        .collect();
    assert_eq!(waits, vec![json!(0), json!(20)]);
    // The suite the report names by hash is the suite the journal recorded reading.
    assert!(
        journal.contains(&suite_hash),
        "the journal names the suite by the same hash"
    );

    // The journal is the evidence: it replays to the same report with no model at all.
    let replayed = wyrd(&dir)
        .args(["replay", "bench/results/run.wyj"])
        .output()
        .unwrap();
    assert_eq!(replayed.status.code(), Some(0), "{}", stdout(&replayed));
    assert!(
        stdout(&replayed).contains("the same"),
        "{}",
        stdout(&replayed)
    );
}

#[test]
fn the_harness_makes_the_same_interactions_with_every_function_compiled() {
    // M20.6: the harness's thirty functions all run as compiled code, asking the run for
    // their effects. The run makes the same interactions, in the same order, from the
    // same call chains, with the same definitions run before each (§13.4) — `calls` and
    // `ran`, which a replay does not compare — and writes the same report. What the
    // real clock answered is all that may differ.
    let measured = |name: &str, compiled: bool| -> (Vec<Value>, Value) {
        let dir = sandbox(name);
        let model = serve(scripts());
        project(&dir, &model, 19_500_000, 5);
        let out = measuring(&dir, &model, KEY, compiled);
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
        // Each run has a stand-in of its own, at an address of its own.
        let journal = fs::read_to_string(dir.join("bench/results/run.wyj"))
            .unwrap()
            .replace(&model.authority, "stand-in");
        let interactions = journal
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter_map(|(_, record)| serde_json::from_str::<Value>(record).ok())
            .filter(|record| record["kind"] == "event")
            .map(|event| json!({ "op": event["op"], "provenance": event["provenance"] }))
            .collect();
        let mut report = report(&dir);
        let facts = report.as_object_mut().unwrap();
        for timed in ["started_at_ms", "finished_at_ms", "measured_on"] {
            facts.remove(timed);
        }
        (interactions, report)
    };
    let (interpreted, interpreted_report) = measured("learnability-interpreted", false);
    let (compiled, compiled_report) = measured("learnability-compiled", true);
    assert!(interpreted.len() > 20, "{interpreted:#?}");
    if let Some(at) = compiled.iter().zip(&interpreted).position(|(a, b)| a != b) {
        panic!(
            "interaction {at} differs\n  compiled:    {}\n  interpreted: {}",
            compiled[at], interpreted[at]
        );
    }
    assert_eq!(compiled.len(), interpreted.len());
    assert_eq!(compiled_report, interpreted_report);
    // The definitions a model request is made after include the compiled ones.
    assert!(
        interpreted.iter().any(|event| event["provenance"]["calls"]
            .as_array()
            .is_some_and(|calls| calls.iter().any(|c| c == "ask"))),
        "{interpreted:#?}"
    );
}

#[test]
fn the_budget_is_never_passed() {
    let dir = sandbox("learnability-budget");
    let model = serve(scripts());
    // Enough for one request's worst case and a little more: the first task runs, and
    // nothing starts that could take the total past the budget.
    project(&dir, &model, 40_000, 5);
    let out = measure(&dir, &model, KEY);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = report(&dir);
    assert!(report["spent_microdollars"].as_i64().unwrap() <= 40_000);
    assert_eq!(report["stopped"], "budget");
    assert_eq!(trial(&report, "first-try")["status"], "converged");
    assert_eq!(trial(&report, "garbled")["status"], "not_run");
    assert!(
        report["g1"].as_str().unwrap().starts_with("incomplete"),
        "{}",
        report["g1"]
    );
}

#[test]
fn the_request_meter_is_never_reached() {
    let dir = sandbox("learnability-meter");
    let model = serve(scripts());
    project(&dir, &model, 19_500_000, 5);
    configure(&dir, |config| config["max_requests"] = json!(4));
    // The broker meters the harness's `Net` to four requests, and would stop the run at
    // a fifth; the harness stops first, so its report is written.
    let out = measure(&dir, &model, KEY);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = report(&dir);
    assert_eq!(report["requests"], 4);
    assert_eq!(report["stopped"], "requests");
    assert_eq!(trial(&report, "never")["status"], "stopped");
    assert_eq!(trial(&report, "garbled")["status"], "not_run");
    assert!(
        report["g1"].as_str().unwrap().starts_with("incomplete"),
        "{}",
        report["g1"]
    );
}

#[test]
fn a_rejected_key_stops_the_run() {
    let dir = sandbox("learnability-key");
    let model = serve(scripts());
    // Three rounds: fewer than G1 is defined at, so no verdict either way.
    project(&dir, &model, 19_500_000, 3);
    let out = measure(&dir, &model, "the-wrong-key");
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = report(&dir);
    assert_eq!(report["stopped"], "api");
    let first = trial(&report, "first-try");
    assert_eq!(first["status"], "error");
    assert!(
        first["note"]
            .as_str()
            .unwrap()
            .contains("authentication_error"),
        "{first}"
    );
    assert_eq!(trial(&report, "second-try")["status"], "not_run");
    assert_eq!(report["spent_microdollars"], 0);
    assert!(
        report["g1"].as_str().unwrap().starts_with("not measured"),
        "{}",
        report["g1"]
    );
}

#[test]
fn a_credential_is_never_handed_to_the_program() {
    let dir = sandbox("learnability-secret");
    fs::write(
        dir.join("peek.wy"),
        "module peek\nfn main() uses { env } {\n    env.get(\"TEST_MODEL_KEY\")\n}\n",
    )
    .unwrap();
    // Named as a credential and given to the program as well: refused before it runs.
    let both = wyrd(&dir)
        .env("TEST_MODEL_KEY", KEY)
        .args(["run", "peek.wy", "--env", "TEST_MODEL_KEY"])
        .args(["--credential", "x-api-key@127.0.0.1:9=TEST_MODEL_KEY"])
        .output()
        .unwrap();
    assert_ne!(both.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&both.stderr).contains("never seen by the program"),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    // Named only as a credential: the program cannot read it.
    let peek = wyrd(&dir)
        .env("TEST_MODEL_KEY", KEY)
        .args(["--json", "run", "peek.wy"])
        .args(["--credential", "x-api-key@127.0.0.1:9=TEST_MODEL_KEY"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&peek.stdout).unwrap();
    assert_eq!(report["value"]["name"], "None", "{report}");
    assert_eq!(report["credentials"][0]["env"], "TEST_MODEL_KEY");
    assert!(!stdout(&peek).contains(KEY));
    // A malformed flag names its shape.
    let bad = wyrd(&dir)
        .args(["run", "peek.wy", "--credential", "api.example.com=X"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&bad.stderr).contains("HEADER@HOST=ENV"));
}

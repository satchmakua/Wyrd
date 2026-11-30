//! Labels on values, held at the sinks (M31, ADR-0036), end to end: programs run by the
//! built binary, against a server on a loopback port that stands in for a web service, a
//! redirect, and a model service. Nothing here reaches a real one.
//!
//! What it holds the toolchain to: a declared field labels what is stored in it and
//! leaves the rest of the record alone; computing carries labels and moving keeps them;
//! a labeled source labels what it answers; every sink refuses labeled data that nothing
//! clears for where it would go, before anything is sent, with the `--clear` flag as the
//! repair; a handler answering in the world's place is not a sink; and a recording with
//! labels replays, previews, and executes under the rules it was made with.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

/// One request the server was sent.
#[derive(Clone, Debug)]
struct Sent {
    method: String,
    path: String,
    body: String,
}

/// A stand-in for a web service and a model service: `GET /data` answers some text,
/// `POST /post` takes anything, `/redirect` sends a request on to `localhost`, and
/// `POST /v1/messages` answers as a model would, repeating what it was asked.
struct Server {
    port: u16,
    sent: Arc<Mutex<Vec<Sent>>>,
}

impl Server {
    fn sent(&self) -> Vec<Sent> {
        self.sent
            .lock()
            .expect("no test panicked holding it")
            .clone()
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The grants a run needs to reach this server, by both of its names.
    fn grants(&self) -> Vec<String> {
        vec![
            "--grant".into(),
            format!("net=127.0.0.1:{}", self.port),
            "--grant".into(),
            format!("net=localhost:{}", self.port),
            "--env".into(),
            format!("BASE={}", self.base()),
        ]
    }

    /// The grants a run needs to ask this server as a model.
    fn model(&self) -> Vec<String> {
        vec![
            "--grant".into(),
            format!("model={MODEL}"),
            "--grant".into(),
            format!("model.endpoint=anthropic={}/v1/messages", self.base()),
        ]
    }
}

const MODEL: &str = "anthropic/test-model";

fn serve() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let port = listener.local_addr().expect("a local address").port();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some((method, path, body)) = read_request(&mut stream) else {
                continue;
            };
            seen.lock()
                .expect("no test panicked holding it")
                .push(Sent {
                    method: method.clone(),
                    path: path.clone(),
                    body: body.clone(),
                });
            let (status, extra, reply) = match (method.as_str(), path.as_str()) {
                (_, "/redirect") => (
                    "307 Temporary Redirect",
                    format!("Location: http://localhost:{port}/post\r\n"),
                    String::new(),
                ),
                ("POST", "/v1/messages") => {
                    let asked: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let prompt = asked["messages"][0]["content"].as_str().unwrap_or("");
                    let reply = json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "text", "text": format!("you asked: {prompt}") }],
                        "stop_reason": "end_turn",
                        "usage": { "input_tokens": 10, "output_tokens": 5 },
                    });
                    ("200 OK", String::new(), reply.to_string())
                }
                ("POST", _) => ("201 Created", String::new(), "taken".to_string()),
                _ => ("200 OK", String::new(), "the forecast for PDX".to_string()),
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

/// Read one request: its method, its path, and as much body as `Content-Length` says.
fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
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
            let mut first = head.lines().next()?.split(' ');
            let method = first.next()?.to_string();
            let path = first.next()?.to_string();
            let body = String::from_utf8_lossy(&bytes[end + 4..end + 4 + length]).into_owned();
            return Some((method, path, body));
        }
    }
}

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).expect("create the sandbox");
    fs::create_dir_all(dir.join("out")).expect("create its output directory");
    fs::write(dir.join("data/sites.txt"), "PDX,Portland\nSEA,Seattle\n").expect("its data");
    dir
}

fn wyrd(dir: &Path, args: &[&str], flags: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .args(flags)
        .output()
        .expect("run wyrd")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| panic!("{why}: {}", stdout(out)))
}

fn flags(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

/// The north-star's struct (§9.9): the name is internal, the id is not.
const SITES: &str = r#"module sites

struct Site { id: Str, name: Str @ {internal} }

fn load(text: Str) -> List[Site] {
    var sites = []
    for line in text.lines() {
        let parts = line.split(",")
        sites.push(Site { id: parts.get(0).unwrap(), name: parts.get(1).unwrap() })
    }
    sites
}

fn main(fs: Fs) -> Str uses { io.fs.read, io.fs.write } {
    let sites = load(fs.read("data/sites.txt")?)
    var ids = ""
    var names = ""
    for site in sites {
        ids = ids ++ site.id ++ "\n"
        names = names ++ site.name ++ "\n"
    }
    fs.write("out/ids.txt", ids)?
    fs.write("out/names.txt", names)?
    names
}
"#;

#[test]
fn a_declared_field_labels_what_it_holds_and_leaves_the_rest_of_the_record_alone() {
    let dir = sandbox("labels-sites");
    fs::write(dir.join("sites.wy"), SITES).unwrap();
    let grant = flags(&["--grant", "fs=.", "--no-ledger"]);

    // The ids are written; the names are not, and the refusal says what would let them.
    let out = wyrd(&dir, &["--json", "run", "sites.wy"], &grant);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["code"], "W8001", "{report}");
    assert_eq!(
        report["flow"],
        json!({
            "operation": "Fs.write",
            "labels": ["internal"],
            "place": "fs:out/names.txt",
            "clear": "--clear internal=fs:out/names.txt",
        })
    );
    assert_eq!(
        report["repair"]["flag"],
        "--clear internal=fs:out/names.txt"
    );
    assert_eq!(
        fs::read_to_string(dir.join("out/ids.txt")).unwrap(),
        "PDX\nSEA\n"
    );
    assert!(!dir.join("out/names.txt").exists());

    let text = stdout(&wyrd(&dir, &["run", "sites.wy"], &grant));
    assert!(
        text.contains(
            "runtime error[W8001]: `Fs.write` would send data labeled `internal` to \
             `fs:out/names.txt`, and no clearance lets it go there"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "repair: if this data may go there, clear it: `--clear internal=fs:out/names.txt`"
        ),
        "{text}"
    );

    // The repair, given, lets them go; the run's value shows what it carries.
    let mut cleared = grant.clone();
    cleared.extend(flags(&["--clear", "internal=fs:out/names.txt"]));
    let out = wyrd(&dir, &["run", "sites.wy"], &cleared);
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(
        stdout(&out).contains(r#"main -> "Portland\nSeattle\n" @ {internal}"#),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        fs::read_to_string(dir.join("out/names.txt")).unwrap(),
        "Portland\nSeattle\n"
    );
    let report = json_of(&wyrd(&dir, &["--json", "run", "sites.wy"], &cleared));
    assert_eq!(report["value"]["kind"], "str");
    assert_eq!(report["value"]["labels"], json!(["internal"]));
    assert_eq!(
        report["labels"],
        json!({ "labels": [], "clearances": ["internal=fs:out/names.txt"] })
    );
}

/// Each field of `Out` is computed from a secret in its own way; what each carries is
/// what the rules for computing and moving say.
const FLOWS: &str = r#"module flows

struct Secret { text: Str @ {s}, n: Int @ {s} }

struct Out {
    upper: Str,
    joined: Str,
    length: Int,
    sum: Int,
    same: Bool,
    plain: Str,
    first: Str,
    second: Str,
    count: Int,
    words: Int,
    has: Bool,
    json: Str,
    mapped: List[Str],
    kept: Int,
    looped: Str,
    matched: Str,
    tried: Str,
    keyed: Int,
    other: Int,
    sorted: Str,
    pushed: Str,
    placed: Str,
    shown: Str,
}

fn again(x: Option[Str]) -> Option[Str] {
    let y = x?
    Some(y ++ "!")
}

fn main() -> Out {
    let secret = Secret { text: "alpha beta", n: 1 }
    let both = ["open", secret.text]
    var looped = ""
    for word in both {
        if word != "open" {
            looped = looped ++ word
        }
    }
    let found = match Some(secret.text) {
        Some(x) -> x
        None -> ""
    }
    var keyed = Map.new()
    keyed.set(secret.text, 1)
    var other = Map.new()
    other.set("k", secret.n)
    other.set("j", 7)
    var pushed = []
    pushed.push("open")
    pushed.push(secret.text)
    var placed = ["a", "b"]
    placed.set(secret.n, "c")
    Out {
        upper: secret.text.upper(),
        joined: "x" ++ secret.text,
        length: secret.text.len(),
        sum: secret.n + 1,
        same: secret.text == "alpha beta",
        plain: "open",
        first: both.first().unwrap(),
        second: both.get(1).unwrap(),
        count: both.len(),
        words: secret.text.split(" ").len(),
        has: both.contains("open"),
        json: json.stringify(both),
        mapped: both.map(fn(w) { w.upper() }),
        kept: both.filter(fn(w) { w.len() > 4 }).len(),
        looped: looped,
        matched: found,
        tried: again(Some(secret.text)).unwrap(),
        keyed: keyed.len(),
        other: other.get("j").unwrap(),
        sorted: both.sorted().first().unwrap(),
        pushed: pushed.get(0).unwrap(),
        placed: placed.get(0).unwrap(),
        shown: secret.n.to_str(),
    }
}
"#;

#[test]
fn computing_carries_labels_and_moving_keeps_them() {
    let dir = sandbox("labels-flows");
    fs::write(dir.join("flows.wy"), FLOWS).unwrap();
    let check = wyrd(&dir, &["check", "flows.wy"], &[]);
    assert!(check.status.success(), "{}", stdout(&check));
    let out = wyrd(&dir, &["--json", "run", "flows.wy", "--no-ledger"], &[]);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    let fields = &report["value"]["fields"];
    let labeled = |name: &str| fields[name]["labels"] == json!(["s"]);
    // Computed from the secret: an operator, a method that reads, a function that
    // reads, a method that reads a list holding it, a branch's explicit value, a
    // pattern, `?`, a key, a sort, a position.
    for name in [
        "upper", "joined", "length", "sum", "same", "second", "words", "has", "json", "kept",
        "looped", "matched", "tried", "keyed", "sorted", "placed", "shown",
    ] {
        assert!(labeled(name), "`{name}` should carry `s`: {}", fields[name]);
    }
    // Moved, or read only for its shape, from what holds no label of its own.
    for name in ["plain", "first", "count", "other", "pushed"] {
        assert!(
            fields[name].get("labels").is_none(),
            "`{name}` should carry nothing: {}",
            fields[name]
        );
    }
    // A list built by `map` holds each item as `f` made it.
    let mapped = &fields["mapped"];
    assert!(mapped.get("labels").is_none(), "{mapped}");
    assert!(mapped["items"][0].get("labels").is_none(), "{mapped}");
    assert_eq!(mapped["items"][1]["labels"], json!(["s"]), "{mapped}");
    // The text face shows each label where it is.
    let text = stdout(&wyrd(&dir, &["run", "flows.wy", "--no-ledger"], &[]));
    assert!(text.contains(r#"upper: "ALPHA BETA" @ {s}"#), "{text}");
    assert!(text.contains(r#"plain: "open","#), "{text}");
}

#[test]
fn a_labeled_source_labels_what_it_answers() {
    let server = serve();
    let dir = sandbox("labels-sources");
    fs::write(
        dir.join("read.wy"),
        r#"module read

fn main(fs: Fs, net: Net) -> List[Str] uses { io.fs.read, io.net, env } {
    let text = fs.read("data/sites.txt")?
    let token = env.get("TOKEN").unwrap()
    let page = net.get(env.get("BASE").unwrap() ++ "/data")?
    [text, token, page.body, "plain"]
}
"#,
    )
    .unwrap();
    let mut given = server.grants();
    given.extend(flags(&[
        "--grant",
        "fs.read=data",
        "--env",
        "TOKEN=t0ken",
        "--label",
        "people=fs:data",
        "--label",
        "secret=env:TOKEN",
        "--label",
        "private=net:127.0.0.1",
        "--no-ledger",
    ]));
    let out = wyrd(&dir, &["--json", "run", "read.wy"], &given);
    assert!(out.status.success(), "{}", stdout(&out));
    let items = &json_of(&out)["value"]["items"];
    assert_eq!(items[0]["labels"], json!(["people"]));
    assert_eq!(items[1]["labels"], json!(["secret"]));
    assert_eq!(items[2]["labels"], json!(["private"]));
    assert!(items[3].get("labels").is_none());
}

const SEND: &str = r#"module send

struct Note { body: Str @ {private} }

fn main(net: Net, model: Model) -> Str uses { io.net, io.model, env } {
    let base = env.get("BASE").unwrap()
    let note = Note { body: "the private plan" }
    let how = env.get("HOW").unwrap()
    if how == "post" {
        return net.post(base ++ "/post", note.body)?.body
    }
    if how == "get" {
        return net.get(base ++ "/data?q=" ++ note.body.replace(" ", "-"))?.body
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
fn every_sink_holds_what_it_sends_to_where_it_goes() {
    let server = serve();
    let dir = sandbox("labels-sinks");
    fs::write(dir.join("send.wy"), SEND).unwrap();
    let run = |how: &str, extra: &[&str]| {
        let mut given = server.grants();
        given.extend(server.model());
        given.extend(flags(&["--env", &format!("HOW={how}"), "--no-ledger"]));
        given.extend(flags(extra));
        wyrd(&dir, &["--json", "run", "send.wy"], &given)
    };
    let refused = |out: &Output, operation: &str, place: &str| {
        assert_eq!(out.status.code(), Some(1), "{}", stdout(out));
        let report = json_of(out);
        assert_eq!(report["code"], "W8001", "{report}");
        assert_eq!(report["flow"]["operation"], operation, "{report}");
        assert_eq!(report["flow"]["place"], place, "{report}");
        assert_eq!(report["flow"]["labels"], json!(["private"]), "{report}");
    };

    // Nothing private: sent, with nothing to clear.
    assert!(run("none", &[]).status.success());
    assert_eq!(server.sent().len(), 1);

    // A POST of the note, a GET with it in the URL, a model asked it: each refused
    // before anything is sent.
    refused(&run("post", &[]), "Net.post", "net:127.0.0.1");
    refused(&run("get", &[]), "Net.get", "net:127.0.0.1");
    refused(
        &run("model", &[]),
        "Model.complete",
        &format!("model:{MODEL}"),
    );
    assert_eq!(server.sent().len(), 1, "{:?}", server.sent());

    // Cleared for the host, the POST is sent, and what the host answered carries the
    // labels of what it was sent.
    let out = run("post", &["--clear", "private=net:127.0.0.1"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(json_of(&out)["value"]["labels"], json!(["private"]));
    let posted = server.sent().last().cloned().unwrap();
    assert_eq!(
        (posted.method.as_str(), posted.path.as_str()),
        ("POST", "/post")
    );
    assert_eq!(posted.body, "the private plan");

    // A redirect is a request to another host, held again: cleared for the first host
    // only, the note never reaches the second.
    let before = server.sent().len();
    let out = run("redirect", &["--clear", "private=net:127.0.0.1"]);
    refused(&out, "Net.post", "net:localhost");
    let after = server.sent();
    assert_eq!(after.len(), before + 1, "{after:?}");
    assert_eq!(after.last().unwrap().path, "/redirect");

    // A model cleared for it is asked, and its answer carries what it was asked.
    let out = run("model", &["--clear", &format!("private=model:{MODEL}")]);
    assert!(out.status.success(), "{}", stdout(&out));
    let value = &json_of(&out)["value"];
    assert_eq!(value["value"], "you asked: the private plan");
    assert_eq!(value["labels"], json!(["private"]));
}

#[test]
fn a_handler_answering_in_the_worlds_place_is_not_a_sink() {
    let dir = sandbox("labels-handler");
    fs::write(
        dir.join("mock.wy"),
        r#"module mock

struct Note { body: Str @ {private} }

fn send(net: Net, body: Str) -> Result uses { io.net } { net.post("http://api.example/notes", body) }

fn main(net: Net) -> Str uses { io.net } {
    let note = Note { body: "the private plan" }
    let answered = handle send(net, note.body) {
        Net.post(url, body) -> resume(Ok(Response { status: 201, headers: Map.new(), body: "kept " ++ body }))
    }
    answered.unwrap().body
}
"#,
    )
    .unwrap();
    let out = wyrd(
        &dir,
        &["--json", "run", "mock.wy"],
        &flags(&["--grant", "net=api.example", "--no-ledger"]),
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let value = &json_of(&out)["value"];
    assert_eq!(value["value"], "kept the private plan");
    assert_eq!(value["labels"], json!(["private"]));
}

#[test]
fn a_capability_narrowed_by_labeled_data_is_narrowed_all_the_same() {
    let server = serve();
    let dir = sandbox("labels-narrow");
    fs::write(
        dir.join("narrow.wy"),
        r#"module narrow

struct Config { host: Str @ {internal} }

fn main(net: Net) -> Str uses { io.net, env } {
    let config = Config { host: env.get("HOST").unwrap() }
    let api = net.narrow(hosts: [config.host])
    api.get(env.get("URL").unwrap())?.body
}
"#,
    )
    .unwrap();
    let run = |url: String| {
        let mut given = server.grants();
        given.extend(flags(&[
            "--env",
            &format!("HOST=127.0.0.1:{}", server.port),
            "--env",
            &format!("URL={url}"),
            "--no-ledger",
        ]));
        wyrd(&dir, &["--json", "run", "narrow.wy"], &given)
    };
    // A narrowing is authority: the labels on what it was made from do not change it.
    let out = run(format!("{}/data", server.base()));
    assert!(out.status.success(), "{}", stdout(&out));
    let value = &json_of(&out)["value"];
    assert_eq!(value["value"], "the forecast for PDX");
    assert!(value.get("labels").is_none(), "{value}");
    let out = run(format!("http://localhost:{}/data", server.port));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(
        json_of(&out)["error"]
            .as_str()
            .unwrap()
            .contains("capability denied"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_recording_with_labels_replays_and_a_preview_is_refused_before_any_act() {
    let dir = sandbox("labels-record");
    fs::write(dir.join("sites.wy"), SITES).unwrap();
    let mut given = flags(&["--grant", "fs=.", "--label", "places=fs:data"]);
    given.extend(flags(&[
        "--clear",
        "internal=fs:out",
        "--clear",
        "places=fs:out",
    ]));

    let mut recorded = given.clone();
    recorded.extend(flags(&["--record", "run.wyj", "--no-ledger"]));
    let out = wyrd(&dir, &["run", "sites.wy"], &recorded);
    assert!(out.status.success(), "{}", stdout(&out));
    let replay = wyrd(&dir, &["replay", "run.wyj"], &[]);
    assert!(replay.status.success(), "{}", stdout(&replay));
    assert!(stdout(&replay).contains("the same"), "{}", stdout(&replay));
    let shown = stdout(&wyrd(&dir, &["journal", "show", "run.wyj"], &[]));
    assert!(shown.contains("labeled  places=fs:data"), "{shown}");
    assert!(
        shown.contains("cleared  internal=fs:out, places=fs:out"),
        "{shown}"
    );
    assert!(shown.contains("answered with {places}"), "{shown}");
    assert!(shown.contains("sending {internal, places}"), "{shown}");
    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"], &[]));
    assert_eq!(shown["run"]["labels"], json!(["places=fs:data"]));
    let events = shown["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["provenance"]["labels_in"] == json!(["internal", "places"])),
        "{shown}"
    );

    // A preview under the same rules but without the clearance for `places` stops at
    // the first write, and writes nothing.
    fs::remove_dir_all(dir.join("out")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    let preview = wyrd(
        &dir,
        &["run", "sites.wy"],
        &flags(&[
            "--grant",
            "fs=.",
            "--label",
            "places=fs:data",
            "--clear",
            "internal=fs:out",
            "--preview",
            "p.wyj",
            "--no-ledger",
        ]),
    );
    assert_eq!(preview.status.code(), Some(1), "{}", stdout(&preview));
    assert!(stdout(&preview).contains("W8001"), "{}", stdout(&preview));
    assert!(fs::read_dir(dir.join("out")).unwrap().next().is_none());

    // Previewed under rules that clear both, it executes under the preview's rules.
    let preview = wyrd(&dir, &["run", "sites.wy"], &{
        let mut p = given.clone();
        p.extend(flags(&["--preview", "ok.wyj", "--no-ledger"]));
        p
    });
    assert!(preview.status.success(), "{}", stdout(&preview));
    assert!(fs::read_dir(dir.join("out")).unwrap().next().is_none());
    let executed = wyrd(&dir, &["run", "--execute", "ok.wyj", "--no-ledger"], &[]);
    assert!(executed.status.success(), "{}", stdout(&executed));
    assert_eq!(
        fs::read_to_string(dir.join("out/names.txt")).unwrap(),
        "Portland\nSeattle\n"
    );
    // The execution cannot be given rules of its own.
    let mixed = wyrd(
        &dir,
        &["run", "--execute", "ok.wyj", "--clear", "internal=fs:out"],
        &[],
    );
    assert_eq!(mixed.status.code(), Some(2), "{}", stdout(&mixed));
}

#[test]
fn the_ledger_says_what_was_sent_and_a_run_without_labels_records_as_before() {
    let dir = sandbox("labels-ledger");
    fs::write(dir.join("sites.wy"), SITES).unwrap();
    let out = wyrd(
        &dir,
        &["run", "sites.wy", "--ledger", "labeled.wyl"],
        &flags(&["--grant", "fs=.", "--clear", "internal=fs:out"]),
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let ledger = fs::read_to_string(dir.join("labeled.wyl")).unwrap();
    assert!(ledger.contains(r#""labels_in":["internal"]"#), "{ledger}");
    assert!(
        ledger.contains(r#""clearances":["internal=fs:out"]"#),
        "{ledger}"
    );

    // A module with no labels, run with none: nothing in its journal or ledger names
    // them, so what a run without labels records is what it recorded before.
    fs::write(
        dir.join("plain.wy"),
        "module plain\n\nfn main(fs: Fs) -> Str uses { io.fs.read, io.fs.write } {\n    \
         let text = fs.read(\"data/sites.txt\")?\n    fs.write(\"out/copy.txt\", text)?\n    \
         text\n}\n",
    )
    .unwrap();
    let out = wyrd(
        &dir,
        &[
            "run",
            "plain.wy",
            "--record",
            "plain.wyj",
            "--ledger",
            "plain.wyl",
        ],
        &flags(&["--grant", "fs=."]),
    );
    assert!(out.status.success(), "{}", stdout(&out));
    for file in ["plain.wyj", "plain.wyl"] {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        for key in ["labels_in", "labels_out", "\"labels\"", "clearances"] {
            assert!(!text.contains(key), "{file} names `{key}`: {text}");
        }
    }
}

#[test]
fn compiled_code_is_refused_a_labeled_module_and_a_flag_that_does_not_read_is_refused() {
    let dir = sandbox("labels-refused");
    fs::write(dir.join("sites.wy"), SITES).unwrap();
    for flag in ["--native", "--compiled"] {
        let out = wyrd(
            &dir,
            &["--json", "run", "sites.wy", flag, "--no-ledger"],
            &[],
        );
        assert_eq!(out.status.code(), Some(1), "{flag}: {}", stdout(&out));
        let report = json_of(&out);
        assert_eq!(report["refusals"][0]["code"], "W4001", "{report}");
        assert_eq!(report["refusals"][0]["repair"]["flag"], flag, "{report}");
    }
    let out = wyrd(
        &dir,
        &[
            "run",
            "sites.wy",
            "--compiled",
            "--clear",
            "internal=fs:out",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(2));
    for (flag, says) in [
        ("--label", "is not `<label>=<place>`"),
        ("--clear", "is not `<label>=<place>`"),
    ] {
        // Refused as a malformed `--grant` is: the run does not start.
        let out = wyrd(&dir, &["run", "sites.wy", flag, "internal"], &[]);
        assert_eq!(out.status.code(), Some(1), "{flag}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(says), "{flag}: {err}");
    }
    let out = wyrd(
        &dir,
        &["run", "sites.wy", "--clear", "secret=env:TOKEN"],
        &[],
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("nothing is sent to it"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

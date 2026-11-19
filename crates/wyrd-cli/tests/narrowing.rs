//! Narrowing by what an operation may be given, end to end: the built binary against a
//! server on a loopback port that stands in for an issue tracker — never a real one.
//!
//! What it holds the toolchain to: a capability narrowed to one repository is refused
//! on any other, however the repository is spelled; a `Net` granted for GET refuses
//! anything else; PATCH and DELETE reach the server only when they were granted; the
//! operator's limits are named as theirs, with the flag that would change them; and a
//! flag that narrows nothing stops the run before it starts.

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
    content_type: Option<String>,
    body: String,
}

/// A stand-in for an issue tracker: two open issues in every repository, and a 2xx for
/// anything done to one.
struct Tracker {
    authority: String,
    sent: Arc<Mutex<Vec<Sent>>>,
}

impl Tracker {
    fn sent(&self) -> Vec<Sent> {
        self.sent
            .lock()
            .expect("no test panicked holding it")
            .clone()
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.authority)
    }

    /// The flags that point the example at this server.
    fn flags(&self) -> Vec<String> {
        vec![
            "--grant".to_string(),
            format!("net={}", self.authority),
            "--env".to_string(),
            format!("ISSUES_API=http://{}", self.authority),
        ]
    }
}

fn serve() -> Tracker {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(request) = read_request(&mut stream) else {
                continue;
            };
            let (status, body) = match request.method.as_str() {
                "GET" => (
                    "200 OK",
                    json!([
                        { "number": 7, "title": "Crash on start" },
                        { "number": 8, "title": "Export as CSV" },
                    ])
                    .to_string(),
                ),
                "POST" => ("201 Created", "{}".to_string()),
                "DELETE" => ("204 No Content", String::new()),
                _ => ("200 OK", "{}".to_string()),
            };
            seen.lock()
                .expect("no test panicked holding it")
                .push(request);
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Tracker { authority, sent }
}

/// Read one request: its head, and as much body as `Content-Length` says.
fn read_request(stream: &mut TcpStream) -> Option<Sent> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let Some(head_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
        let header = |name: &str| {
            head.lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(header, _)| header.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim().to_string())
        };
        let length = header("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        if bytes.len() >= head_end + 4 + length {
            let mut first = head.lines().next().unwrap_or("").split(' ');
            return Some(Sent {
                method: first.next().unwrap_or("").to_string(),
                path: first.next().unwrap_or("").to_string(),
                content_type: header("content-type"),
                body: String::from_utf8_lossy(&bytes[head_end + 4..head_end + 4 + length])
                    .into_owned(),
            });
        }
    }
}

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the sandbox");
    dir
}

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run(dir: &Path, args: &[&str], flags: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .args(flags)
        .output()
        .expect("run wyrd")
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| panic!("{why}: {}", stdout(out)))
}

/// The issues example in a sandbox, run against `tracker` with these further flags.
fn issues(dir: &Path, tracker: &Tracker, more: &[&str]) -> Output {
    let mut flags = tracker.flags();
    flags.extend(more.iter().map(ToString::to_string));
    run(dir, &["run", "issues.wy"], &flags)
}

fn issues_sandbox(name: &str) -> PathBuf {
    let dir = sandbox(name);
    fs::copy(example("issues.wy"), dir.join("issues.wy")).expect("the example");
    dir
}

#[test]
fn a_declared_capability_does_its_work_over_the_net_it_was_handed() {
    let tracker = serve();
    let dir = issues_sandbox("narrowing-works");
    let out = issues(
        &dir,
        &tracker,
        &[
            "--grant",
            "net.methods=GET,POST",
            "--grant",
            "Issues.repo=satchel/wyrd",
        ],
    );
    let text = stdout(&out);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("#7 Crash on start: labelled bug"), "{text}");
    assert!(text.contains("#8 Export as CSV: left as it is"), "{text}");
    assert!(text.contains("main -> Ok(2)"), "{text}");

    // Three requests, each what its operation is: one read, two writes, the writes
    // sent as JSON.
    let sent = tracker.sent();
    let made: Vec<(&str, &str)> = sent
        .iter()
        .map(|request| (request.method.as_str(), request.path.as_str()))
        .collect();
    assert_eq!(
        made,
        [
            ("GET", "/repos/satchel/wyrd/issues"),
            ("POST", "/repos/satchel/wyrd/issues/7/labels"),
            ("POST", "/repos/satchel/wyrd/issues/7/comments"),
        ]
    );
    assert_eq!(sent[1].body, "{\"labels\":[\"bug\"]}");
    assert_eq!(sent[1].content_type.as_deref(), Some("application/json"));
    assert_eq!(sent[2].body, "{\"body\":\"Thanks. Labelled as a bug.\"}");
}

#[test]
fn a_capability_narrowed_to_one_repository_is_refused_on_any_other_however_it_is_spelled() {
    let tracker = serve();
    let dir = issues_sandbox("narrowing-repo");
    let granted = ["--grant", "Issues.repo=satchel/wyrd"];
    for repo in [
        "satchel/other",
        "Satchel/Wyrd",
        "satchel/wyrd/",
        "satchel/wyrd/../other",
        "satchel%2Fwyrd",
    ] {
        let asked = format!("ISSUES_REPO={repo}");
        let mut more = granted.to_vec();
        more.extend(["--env", asked.as_str()]);
        let out = issues(&dir, &tracker, &more);
        let text = stdout(&out);
        assert!(!out.status.success(), "{repo}: {text}");
        let refusal = format!(
            "runtime error[W2110]: capability denied: this run's grant of `Issues` is for \
             `repo: \"satchel/wyrd\"`, and `list` was given `repo: {repo:?}`"
        );
        assert!(text.contains(&refusal), "{repo}: {text}");
        let flag = format!("grant it: `--grant Issues.repo={repo}`");
        assert!(text.contains(&flag), "{repo}: {text}");
    }
    assert!(
        tracker.sent().is_empty(),
        "nothing was sent for any of them"
    );

    // The same refusal as data: which capability, what kind of limit, whose, what it
    // allows, and what was asked.
    let mut flags = tracker.flags();
    flags.extend(
        [
            "--grant",
            "Issues.repo=satchel/wyrd",
            "--env",
            "ISSUES_REPO=satchel/other",
        ]
        .map(String::from),
    );
    let report = json_of(&run(&dir, &["--json", "run", "issues.wy"], &flags));
    assert_eq!(report["status"], "error");
    assert_eq!(report["code"], "W2110");
    assert_eq!(
        report["limit"],
        json!({
            "capability": "Issues",
            "limit": "argument",
            "set_by": "operator",
            "allows": ["repo: \"satchel/wyrd\""],
            "asked": "list(repo: \"satchel/other\")",
        })
    );
    assert_eq!(
        report["repair"]["flag"],
        "--grant Issues.repo=satchel/other"
    );
    assert!(tracker.sent().is_empty());

    // Granted both, the other repository is reached.
    let out = issues(
        &dir,
        &tracker,
        &[
            "--grant",
            "Issues.repo=satchel/wyrd",
            "--grant",
            "Issues.repo=satchel/other",
            "--env",
            "ISSUES_REPO=satchel/other",
        ],
    );
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(tracker.sent()[0].path, "/repos/satchel/other/issues");
}

#[test]
fn a_net_granted_for_get_refuses_a_post() {
    let tracker = serve();
    let dir = issues_sandbox("narrowing-get-only");
    let out = issues(&dir, &tracker, &["--grant", "net.methods=GET"]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains(
            "runtime error[W2110]: capability denied: this run's grant of `Net` does not \
             authorize `POST` requests (granted: GET)"
        ),
        "{text}"
    );
    assert!(
        text.contains("grant it: `--grant net.methods=GET,POST`"),
        "{text}"
    );
    // The read was made. The write was not.
    let sent = tracker.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "GET");

    // A budget of requests is the operator's too: the third request is one too many.
    let out = issues(&dir, &tracker, &["--grant", "net.requests=2"]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("this run's budget for `Net` is exhausted"),
        "{text}"
    );
    assert!(
        text.contains("--grant net.requests=<a larger budget>"),
        "{text}"
    );
    assert_eq!(tracker.sent().len(), 3, "two more, and not the third");
}

/// Amend a thing, then remove it.
const AMEND: &str = "module amend

fn main(net: Net) -> Result uses { io.net, io.print, env } {
    let thing = env.get(\"THING\").unwrap_or(\"\")
    let amended = net.patch(thing, Map.from([[\"state\", \"closed\"]]))?
    io.print(\"amended: \" ++ amended.status)
    let removed = net.delete(thing)?
    io.print(\"removed: \" ++ removed.status)
    Ok(removed.status)
}
";

#[test]
fn patch_and_delete_reach_a_server_only_when_they_were_granted() {
    let tracker = serve();
    let dir = sandbox("narrowing-methods");
    fs::write(dir.join("amend.wy"), AMEND).expect("the program");
    let thing = format!("THING={}", tracker.url("/things/7"));
    let flags = |more: &[&str]| -> Vec<String> {
        let mut flags = vec![
            "--grant".to_string(),
            format!("net={}", tracker.authority),
            "--env".to_string(),
            thing.clone(),
        ];
        flags.extend(more.iter().map(ToString::to_string));
        flags
    };

    // Granted only GET: neither is made.
    let out = run(
        &dir,
        &["run", "amend.wy"],
        &flags(&["--grant", "net.methods=GET"]),
    );
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("does not authorize `PATCH` requests (granted: GET)"),
        "{text}"
    );
    assert!(tracker.sent().is_empty());

    // Granted PATCH: the amendment is made, as JSON, and the removal is refused.
    let patch_only = flags(&["--grant", "net.methods=GET,PATCH"]);
    let out = run(&dir, &["run", "amend.wy"], &patch_only);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("amended: 200"), "{text}");
    assert!(
        text.contains("does not authorize `DELETE` requests (granted: GET, PATCH)"),
        "{text}"
    );
    assert!(
        text.contains("--grant net.methods=GET,PATCH,DELETE"),
        "{text}"
    );
    let sent = tracker.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].method.as_str(), sent[0].path.as_str()),
        ("PATCH", "/things/7")
    );
    assert_eq!(sent[0].body, "{\"state\":\"closed\"}");
    assert_eq!(sent[0].content_type.as_deref(), Some("application/json"));

    // Granted the host with no limit on methods: both are made, and the run is on the
    // record as what it was.
    let mut recorded = vec!["run", "amend.wy", "--record", "amend.wyj"];
    let all = flags(&[]);
    let out = run(&dir, &recorded, &all);
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("amended: 200\nremoved: 204\n"), "{text}");
    let sent = tracker.sent();
    let made: Vec<&str> = sent[1..]
        .iter()
        .map(|request| request.method.as_str())
        .collect();
    assert_eq!(made, ["PATCH", "DELETE"]);
    assert_eq!(sent[2].body, "", "a DELETE carries no body");

    recorded.clear();
    let shown = json_of(&run(&dir, &["--json", "journal", "show", "amend.wyj"], &[]));
    let requests: Vec<&str> = shown["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["op"] == "http")
        .filter_map(|event| event["args"]["method"].as_str())
        .collect();
    assert_eq!(requests, ["PATCH", "DELETE"]);
    let replayed = run(&dir, &["replay", "amend.wyj"], &[]);
    assert!(
        stdout(&replayed).contains("the same"),
        "{}",
        stdout(&replayed)
    );
    assert_eq!(tracker.sent().len(), 3, "a replay sends nothing");
}

#[test]
fn a_grant_that_narrows_nothing_stops_the_run_before_it_starts() {
    let tracker = serve();
    let dir = issues_sandbox("narrowing-nothing");
    // A parameter no operation of `Issues` has: the run does not start, and the flag
    // that was probably meant is offered.
    let out = issues(&dir, &tracker, &["--grant", "Issues.rep=satchel/wyrd"]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.starts_with("not run — a grant narrows something this program does not have:"),
        "{text}"
    );
    assert!(
        text.contains(
            "error[W2112]: `--grant Issues.rep=satchel/wyrd` narrows nothing: no operation of \
             `Issues` takes a `rep`"
        ),
        "{text}"
    );
    assert!(
        text.contains("repair: write it as `--grant Issues.repo=satchel/wyrd`"),
        "{text}"
    );
    let mut flags = tracker.flags();
    flags.extend(["--grant", "Tickets.repo=satchel/wyrd"].map(String::from));
    let report = json_of(&run(&dir, &["--json", "run", "issues.wy"], &flags));
    assert_eq!(report["status"], "refused");
    assert_eq!(report["refusals"][0]["code"], "W2112");
    assert!(report["refusals"][0]["message"]
        .as_str()
        .unwrap_or("")
        .contains("this module declares no capability `Tickets`"));
    assert!(tracker.sent().is_empty(), "nothing ran");

    // A narrowing of a capability the run was not granted is refused where the flags
    // are read, as is a method that is not one.
    for (grants, says) in [
        (
            vec!["net.methods=GET"],
            "this run grants none: add `net=<host>`",
        ),
        (
            vec!["net=127.0.0.1", "net.methods=GET,FETCH"],
            "`FETCH` is not a method a `Net` can use",
        ),
        (vec!["model.tokens=100"], "add `model=<provider>/<id>`"),
    ] {
        let flags: Vec<String> = grants
            .iter()
            .flat_map(|grant| ["--grant".to_string(), (*grant).to_string()])
            .collect();
        let out = run(&dir, &["run", "issues.wy"], &flags);
        assert!(!out.status.success(), "{grants:?}");
        let problem = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(problem.contains(says), "{grants:?}: {problem}");
    }
}

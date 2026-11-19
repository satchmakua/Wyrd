//! Preview and execute, end to end: the built binary against a server on a loopback
//! port that stands in for an issue tracker — never a real one.
//!
//! What it holds the toolchain to: a preview makes a run's observations and none of its
//! acts, and says what the acts would be; an execution does exactly those, from what
//! the preview saw, however the world has changed since; a program that was edited, or
//! a preview that was, is stopped before the first act that was not previewed; and
//! nothing is written or sent during a preview.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

const AUTH: &str = "Bearer test-token-not-a-secret";

/// One request the tracker was sent.
#[derive(Clone, Debug)]
struct Sent {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

/// A stand-in for an issue tracker whose open issues a test can change.
struct Tracker {
    authority: String,
    sent: Arc<Mutex<Vec<Sent>>>,
    issues: Arc<Mutex<Value>>,
}

impl Tracker {
    fn sent(&self) -> Vec<Sent> {
        self.sent
            .lock()
            .expect("no test panicked holding it")
            .clone()
    }

    /// What was sent, as `METHOD path`.
    fn made(&self) -> Vec<String> {
        self.sent()
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    /// Change what the tracker says is open.
    fn now_open(&self, issues: Value) {
        *self.issues.lock().expect("no test panicked holding it") = issues;
    }

    /// The flags that point the issues example at this tracker.
    fn flags(&self) -> Vec<String> {
        [
            "--grant".to_string(),
            format!("net={}", self.authority),
            "--grant".to_string(),
            "Issues.repo=satchel/wyrd".to_string(),
            "--env".to_string(),
            format!("ISSUES_API=http://{}", self.authority),
        ]
        .to_vec()
    }
}

fn serve() -> Tracker {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let issues = Arc::new(Mutex::new(json!([
        { "number": 7, "title": "Crash on start" },
        { "number": 8, "title": "Export as CSV" },
    ])));
    let (seen, open) = (Arc::clone(&sent), Arc::clone(&issues));
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(request) = read_request(&mut stream) else {
                continue;
            };
            let (status, body) = if request.method == "GET" {
                let open = open.lock().expect("no test panicked holding it");
                ("200 OK", open.to_string())
            } else {
                ("201 Created", "{\"id\":4001}".to_string())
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
    Tracker {
        authority,
        sent,
        issues,
    }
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
                authorization: header("authorization"),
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
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/issues.wy"),
        dir.join("issues.wy"),
    )
    .expect("the example");
    dir
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn wyrd(dir: &Path, args: &[&str], flags: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .env("TRACKER_AUTH", AUTH)
        .args(args)
        .args(flags)
        .output()
        .expect("run wyrd")
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| panic!("{why}: {}", stdout(out)))
}

/// Preview the issues example to `preview.wyj`, and return what the preview printed.
fn previewed(dir: &Path, tracker: &Tracker) -> String {
    let out = wyrd(
        dir,
        &["run", "issues.wy", "--preview", "preview.wyj"],
        &tracker.flags(),
    );
    let text = stdout(&out);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text
}

const LABELS: &str = "POST /repos/satchel/wyrd/issues/7/labels";
const COMMENTS: &str = "POST /repos/satchel/wyrd/issues/7/comments";

#[test]
fn a_preview_says_what_a_run_would_do_and_does_none_of_it() {
    let tracker = serve();
    let dir = sandbox("preview-shows");
    let text = previewed(&dir, &tracker);

    // The run looked — one read of the open issues — and did not act.
    assert_eq!(tracker.made(), ["GET /repos/satchel/wyrd/issues"]);
    // What it would do is listed, each act with what it would send.
    assert!(
        text.contains("preview — nothing was written or sent. This run would make 2 acts:"),
        "{text}"
    );
    let labels = format!(
        "  1. POST http://{}/repos/satchel/wyrd/issues/7/labels  (18 bytes)",
        tracker.authority
    );
    assert!(text.contains(&labels), "{text}");
    assert!(text.contains("       {\"labels\":[\"bug\"]}"), "{text}");
    assert!(
        text.contains("       {\"body\":\"Thanks. Labelled as a bug.\"}"),
        "{text}"
    );
    assert!(text.contains("each act was taken to succeed"), "{text}");
    assert!(
        text.contains(
            "to do exactly this, and stop before anything else: wyrd run --execute preview.wyj"
        ),
        "{text}"
    );

    // The preview is a journal: it verifies, says what it is, and names each act as
    // one that would be made.
    let verified = wyrd(&dir, &["journal", "verify", "preview.wyj"], &[]);
    assert!(verified.status.success(), "{}", stdout(&verified));
    let shown = stdout(&wyrd(&dir, &["journal", "show", "preview.wyj"], &[]));
    assert!(
        shown.contains("a preview: 2 acts recorded and not performed"),
        "{shown}"
    );
    assert_eq!(shown.matches("  would POST http://").count(), 2, "{shown}");
    let events = json_of(&wyrd(
        &dir,
        &["--json", "journal", "show", "preview.wyj"],
        &[],
    ));
    assert_eq!(events["run"]["preview"], true);
    let acts: Vec<&Value> = events["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["previewed"] == true)
        .collect();
    assert_eq!(acts.len(), 2);
    assert!(acts[0]["described"]
        .as_str()
        .unwrap()
        .starts_with("would POST "));

    // The same, for a tool: a previewed run is not a run that happened.
    let dir = sandbox("preview-shows-json");
    let mut flags = tracker.flags();
    flags.extend(["--preview", "preview.wyj"].map(String::from));
    let report = json_of(&wyrd(&dir, &["--json", "run", "issues.wy"], &flags));
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["status"], "previewed");
    let acts = report["preview"]["acts"].as_array().expect("acts");
    assert_eq!(acts.len(), 2);
    assert_eq!(acts[0]["act"], "POST");
    assert_eq!(acts[0]["text"], "{\"labels\":[\"bug\"]}");
    assert_eq!(acts[0]["operation"], "Net.post");
    assert_eq!(acts[1]["bytes"], 37);
    assert!(report["preview"]["assumed"]
        .as_str()
        .unwrap()
        .contains("taken to succeed"));
    assert_eq!(
        tracker
            .made()
            .iter()
            .filter(|made| made.starts_with("POST"))
            .count(),
        0,
        "two previews, and still nothing sent"
    );
}

#[test]
fn an_execution_does_exactly_what_was_previewed_after_the_world_has_changed() {
    let tracker = serve();
    let dir = sandbox("preview-executes");
    previewed(&dir, &tracker);

    // Since the preview, another crash has been reported and the first was renamed.
    // The run that was approved saw neither, and what is executed is that run.
    tracker.now_open(json!([
        { "number": 7, "title": "Renamed since" },
        { "number": 9, "title": "Crash on save" },
    ]));
    let out = wyrd(&dir, &["run", "--execute", "preview.wyj"], &[]);
    let text = stdout(&out);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("#7 Crash on start: labelled bug"), "{text}");
    assert!(
        text.contains("executed preview.wyj: 2 of 2 previewed acts performed"),
        "{text}"
    );
    // The tracker was asked nothing again, and sent exactly the two acts previewed.
    assert_eq!(
        tracker.made(),
        ["GET /repos/satchel/wyrd/issues", LABELS, COMMENTS]
    );
    let sent = tracker.sent();
    assert_eq!(sent[1].body, "{\"labels\":[\"bug\"]}");
    assert_eq!(sent[2].body, "{\"body\":\"Thanks. Labelled as a bug.\"}");

    // An execution can be recorded like any run, and the record is of what happened:
    // the acts made, with what the service really answered.
    let out = wyrd(
        &dir,
        &[
            "--json",
            "run",
            "--execute",
            "preview.wyj",
            "--record",
            "done.wyj",
        ],
        &[],
    );
    let report = json_of(&out);
    assert_eq!(report["status"], "ok");
    assert_eq!(
        report["execution"],
        json!({
            "preview": "preview.wyj",
            "head": report["execution"]["head"],
            "performed": 2,
            "previewed": 2,
            "complete": true,
            "stopped": null,
        })
    );
    let done = json_of(&wyrd(&dir, &["--json", "journal", "show", "done.wyj"], &[]));
    assert_eq!(done["run"]["preview"], false);
    let posts: Vec<&Value> = done["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["args"]["method"] == "POST")
        .collect();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[0]["result"]["ok"]["status"], 201,
        "the real answer, not the assumed one"
    );
    assert!(posts.iter().all(|post| post.get("previewed").is_none()));
}

#[test]
fn an_edited_program_is_stopped_before_its_first_act_that_was_not_previewed() {
    let tracker = serve();
    let dir = sandbox("preview-edited");
    previewed(&dir, &tracker);
    let program = fs::read_to_string(dir.join("issues.wy")).expect("the example");

    // It would label differently: stopped before any act.
    fs::write(
        dir.join("relabel.wy"),
        program.replace("\"bug\"", "\"defect\""),
    )
    .unwrap();
    let out = wyrd(
        &dir,
        &["run", "relabel.wy", "--execute", "preview.wyj"],
        &[],
    );
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("stopped at event 1, before anything the preview did not record:"),
        "{text}"
    );
    assert!(text.contains("the preview recorded: would POST "), "{text}");
    assert!(text.contains("this run asked for:   POST "), "{text}");
    assert!(
        text.contains("0 of 2 previewed acts performed, and nothing that was not previewed"),
        "{text}"
    );
    assert_eq!(tracker.made().len(), 1, "only the preview's own read");

    // It would comment differently: the label, which was previewed, is made, and the
    // run is stopped before the comment.
    let reworded = program.replace("Thanks. Labelled as a bug.", "Closing this.");
    fs::write(dir.join("reword.wy"), reworded).unwrap();
    let out = wyrd(
        &dir,
        &["--json", "run", "reword.wy", "--execute", "preview.wyj"],
        &[],
    );
    assert!(!out.status.success());
    let report = json_of(&out);
    assert_eq!(report["status"], "stopped");
    assert_eq!(report["execution"]["performed"], 1);
    assert_eq!(report["execution"]["complete"], false);
    assert_eq!(report["execution"]["stopped"]["at"], "event 2");
    assert_eq!(
        tracker.made(),
        ["GET /repos/satchel/wyrd/issues", LABELS],
        "the comment that was not previewed was not sent"
    );

    // It would ask for more than the preview was granted: not run at all.
    let greedy = program.replace(
        "fn main(net: Net, issues: Issues)",
        "fn main(net: Net, issues: Issues, fs: Fs)",
    );
    fs::write(dir.join("greedy.wy"), greedy).unwrap();
    let out = wyrd(&dir, &["run", "greedy.wy", "--execute", "preview.wyj"], &[]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("asks for `fs: Fs`, which the preview was not granted"),
        "{text}"
    );
    assert!(text.contains("nothing was done"), "{text}");
    assert_eq!(tracker.made().len(), 2);
}

#[test]
fn a_journal_that_no_longer_matches_or_is_not_a_preview_is_not_executed() {
    let tracker = serve();
    let dir = sandbox("preview-refused");
    previewed(&dir, &tracker);

    // An edited preview: one byte of what would be sent. Its chain no longer holds.
    let preview = fs::read_to_string(dir.join("preview.wyj")).expect("the preview");
    let edited = preview.replace("Labelled as a bug", "Labelled as a pig");
    assert_ne!(edited, preview);
    fs::write(dir.join("edited.wyj"), edited).unwrap();
    let out = wyrd(&dir, &["run", "--execute", "edited.wyj"], &[]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.starts_with("not executed — `edited.wyj` is broken at record"),
        "{text}"
    );
    assert!(text.contains("nothing was done"), "{text}");

    // A recording is of acts already made.
    let mut flags = tracker.flags();
    flags.extend(["--record", "recorded.wyj"].map(String::from));
    assert!(wyrd(&dir, &["run", "issues.wy"], &flags).status.success());
    let before = tracker.made().len();
    let out = wyrd(&dir, &["run", "--execute", "recorded.wyj"], &[]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("not a preview"), "{text}");
    assert_eq!(tracker.made().len(), before, "nothing was sent again");

    // A preview of a run that was refused says nothing of what it would have done.
    let narrow: Vec<String> = [
        "--grant".to_string(),
        format!("net={}", tracker.authority),
        "--grant".to_string(),
        "net.methods=GET".to_string(),
        "--env".to_string(),
        format!("ISSUES_API=http://{}", tracker.authority),
        "--preview".to_string(),
        "refused.wyj".to_string(),
    ]
    .to_vec();
    let out = wyrd(&dir, &["run", "issues.wy"], &narrow);
    assert!(
        !out.status.success(),
        "a POST was not granted: {}",
        stdout(&out)
    );
    // That preview looked once before it was refused; nothing after it is sent.
    let before = tracker.made().len();
    let out = wyrd(&dir, &["run", "--execute", "refused.wyj"], &[]);
    let text = stdout(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("the previewed run did not finish"), "{text}");

    // An execution runs under what its preview ran under: the flags that say so are
    // not accepted beside it.
    let out = wyrd(
        &dir,
        &[
            "run",
            "--execute",
            "preview.wyj",
            "--grant",
            "net=evil.example",
        ],
        &[],
    );
    assert!(!out.status.success());
    let problem = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(problem.contains("cannot be used with"), "{problem}");
    assert_eq!(tracker.made().len(), before);
}

/// Take a note, then tell the tracker: one write and one request.
const NOTE: &str = "module note

fn main(fs: Fs, net: Net) -> Result uses { io.fs.read, io.fs.write, io.net, io.print, env } {
    let api = env.get(\"ISSUES_API\").unwrap_or(\"\")
    fs.write(\"out/note.txt\", \"seen by the run\")?
    let note = fs.read(\"out/note.txt\")?
    io.print(\"note: \" ++ note)
    let sent = net.post(api ++ \"/notes\", Map.from([[\"note\", note]]))?
    io.print(\"sent: \" ++ sent.status)
    Ok(sent.status)
}
";

#[test]
fn nothing_is_written_during_a_preview_and_the_key_is_the_hosts_at_execution() {
    let tracker = serve();
    let dir = sandbox("preview-writes");
    fs::write(dir.join("note.wy"), NOTE).expect("the program");
    let flags: Vec<String> = [
        "--grant".to_string(),
        format!("net={}", tracker.authority),
        "--grant".to_string(),
        "fs=out".to_string(),
        "--env".to_string(),
        format!("ISSUES_API=http://{}", tracker.authority),
        "--credential".to_string(),
        format!("authorization@{}=TRACKER_AUTH", tracker.authority),
        "--preview".to_string(),
        "preview.wyj".to_string(),
    ]
    .to_vec();
    let out = wyrd(&dir, &["run", "note.wy"], &flags);
    let text = stdout(&out);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The file the run "wrote" reads back to it, and was never written.
    assert!(
        text.contains("note: seen by the run\nsent: 200\n"),
        "{text}"
    );
    assert!(
        !dir.join("out").exists(),
        "nothing was written during the preview"
    );
    assert!(tracker.sent().is_empty(), "and nothing was sent");
    assert!(
        text.contains("  1. write out/note.txt  (15 bytes)"),
        "{text}"
    );
    assert!(text.contains("       seen by the run"), "{text}");
    assert!(text.contains("/notes  (26 bytes)"), "{text}");

    // Executed, both are done, and the request carries the key the preview named,
    // read again from the environment: the journal never held it.
    let preview = fs::read_to_string(dir.join("preview.wyj")).expect("the preview");
    assert!(
        !preview.contains(AUTH),
        "the key is not the preview's to hold"
    );
    let out = wyrd(&dir, &["run", "--execute", "preview.wyj"], &[]);
    let text = stdout(&out);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("sent: 201"),
        "what the service really answered: {text}"
    );
    assert_eq!(
        fs::read_to_string(dir.join("out/note.txt")).expect("the note"),
        "seen by the run"
    );
    let sent = tracker.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].authorization.as_deref(), Some(AUTH));
    assert_eq!(sent[0].body, "{\"note\":\"seen by the run\"}");

    // Without the key in the environment, the execution does not start.
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(&dir)
        .env_remove("TRACKER_AUTH")
        .args(["run", "--execute", "preview.wyj"])
        .output()
        .expect("run wyrd");
    assert!(!out.status.success());
    let problem = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(problem.contains("`TRACKER_AUTH` is not set"), "{problem}");
    assert_eq!(tracker.sent().len(), 1, "nothing more was sent");
}

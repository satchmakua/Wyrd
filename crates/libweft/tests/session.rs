//! A session embedded in a process: its calls held to its grants by the broker,
//! recorded by the journal, and answered from the record on replay — at call
//! granularity, which is what a process allows (§15.4).

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use libweft::protocol::{self, SCHEMA};
use libweft::{process_note, CallError, Session, SessionConfig, CEILING};
use serde_json::Value;
use weft_host::RealHost;
use weft_journal::{read, Clock, Recorder, Recording, Replay};
use wyrd_eval::{Grants, NoWorld, Principal, Run, RuntimeError};

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/in.txt"), "hello").unwrap();
    fs::write(dir.join("data/b.txt"), "b").unwrap();
    fs::write(dir.join("secret.txt"), "not for you").unwrap();
    dir
}

fn config(grants: &[&str]) -> SessionConfig {
    SessionConfig {
        grants: Grants::parse(grants).unwrap(),
        env: BTreeMap::from([
            ("GREETING".to_string(), Some("hi".to_string())),
            ("PATH".to_string(), None),
        ]),
        principal: Principal::parse("agent:triage").unwrap(),
        net_requests: None,
    }
}

fn recording(dir: &Path, grants: &[&str]) -> Recording {
    Recording {
        policies: Vec::new(),
        labels: Vec::new(),
        clearances: Vec::new(),
        durable: false,
        wyrd: "test".to_string(),
        recorded_at_ms: 0,
        program_path: "agent.py".to_string(),
        source: "print('hello')\n".to_string(),
        definitions: Vec::new(),
        entry: "process".to_string(),
        grants: grants.iter().map(ToString::to_string).collect(),
        env: vec![
            ("GREETING".to_string(), Some("hi".to_string())),
            ("PATH".to_string(), None),
        ],
        seed: 0,
        max_steps: 0,
        clock: Clock {
            real: true,
            start_ms: 0,
        },
        cwd: dir.display().to_string(),
        principal: Principal::parse("agent:triage").unwrap(),
        credentials: Vec::new(),
        process: Some(process_note("test-sdk 0.1", None)),
    }
}

fn ended(calls: u64) -> Run {
    Run {
        value: wyrd_eval::Value::Unit,
        output: Vec::new(),
        performances: calls,
        native: wyrd_eval::NativeStats::default(),
        actors: wyrd_eval::ActorStats::default(),
    }
}

/// Serve `count` requests on a loopback port, each answered 200 `ok`.
fn serve(count: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let authority = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for _ in 0..count {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 4096];
            while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&buffer[..n]),
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    authority
}

#[test]
fn every_call_is_held_to_the_grants() {
    let dir = sandbox("libweft-grants");
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
    assert_eq!(session.read("data/in.txt").unwrap(), "hello");
    assert_eq!(session.list("data").unwrap(), vec!["b.txt", "in.txt"]);
    assert!(session.exists("data/in.txt").unwrap());
    // A failure the world answers is the process's to handle: the session goes on.
    assert!(matches!(
        session.read("data/missing.txt"),
        Err(CallError::Failed(_))
    ));
    // The environment is what the operator named, and nothing else (§13.8).
    assert_eq!(session.env("GREETING").unwrap(), Some("hi".to_string()));
    assert_eq!(session.env("HOME_OF_SOMEONE").unwrap(), None);
    // Reading for writing is refused before the filesystem is asked anything.
    let denied = session.write("data/in.txt", "changed").unwrap_err();
    assert!(matches!(denied, CallError::Denied { .. }), "{denied}");
    assert_eq!(
        fs::read_to_string(dir.join("data/in.txt")).unwrap(),
        "hello"
    );
    // And a denial ends the session, as it ends a run.
    assert!(matches!(
        session.read("data/in.txt"),
        Err(CallError::Stopped(_))
    ));
    assert!(session.stopped().is_some());

    // A path that leaves the grant as written is refused, and names the grant.
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
    match session.read("data/../secret.txt").unwrap_err() {
        CallError::Denied { grant, .. } => {
            let grant = grant.unwrap();
            assert!(
                grant.starts_with("--grant fs.read=") && grant.ends_with("secret.txt"),
                "{grant}"
            );
        }
        other => panic!("{other}"),
    }

    // No network was granted: the refusal names the flag.
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
    match session.get("http://127.0.0.1:9/x", Vec::new()).unwrap_err() {
        CallError::Denied { grant, .. } => assert_eq!(grant.as_deref(), Some("--grant net=<host>")),
        other => panic!("{other}"),
    }
}

#[test]
fn a_citation_is_held_as_a_read_is() {
    let dir = sandbox("libweft-cite");
    // Within the grant: the file's size and hashes, and never its bytes.
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
    let evidence = session.cite("data/in.txt", "test.note").unwrap();
    assert_eq!(evidence.size, 5);
    assert_eq!(evidence.blake3, blake3::hash(b"hello").to_hex().as_str());
    // SHA-256 of "hello", as any standard library computes it.
    assert_eq!(
        evidence.sha256,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    // A kind is a name; a file that is not there is the world's answer. Neither ends
    // the session.
    assert!(matches!(
        session.cite("data/in.txt", "two words"),
        Err(CallError::Failed(_))
    ));
    assert!(matches!(
        session.cite("data/missing.txt", "test.note"),
        Err(CallError::Failed(_))
    ));
    assert_eq!(session.calls(), 2, "the bad kind reached nothing");

    // Outside the grant, as written or as it resolves: refused exactly as a read is,
    // before the file is opened, and the session ends.
    for path in ["secret.txt", "data/../secret.txt"] {
        let mut read = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
        let mut cite = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
        let refused = read.read(path).unwrap_err();
        assert!(matches!(refused, CallError::Denied { .. }), "{refused}");
        assert_eq!(cite.cite(path, "test.note").unwrap_err(), refused);
        assert!(matches!(
            cite.cite("data/in.txt", "test.note"),
            Err(CallError::Stopped(_))
        ));
    }
    // And with no filesystem granted at all, it names the flag a read names.
    let mut session = Session::new(RealHost::in_dir(&dir), config(&[])).unwrap();
    match session.cite("data/in.txt", "test.note").unwrap_err() {
        CallError::Denied { grant, .. } => {
            assert_eq!(grant.as_deref(), Some("--grant fs.read=<path>"));
        }
        other => panic!("{other}"),
    }
}

#[test]
fn a_session_refuses_a_grant_it_could_not_hold_anything_to() {
    // A process calls its model itself. A session that accepted `model=` would be
    // promising a limit on calls it never sees.
    for grant in [
        "model=anthropic/claude-haiku-5-5",
        "model.price=anthropic/claude-haiku-5-5=1:5",
        "model.endpoint=anthropic=http://127.0.0.1:9/v1/messages",
    ] {
        let refused = Session::new(NoWorld, config(&[grant])).expect_err(grant);
        assert!(
            refused.contains("a session does not broker model calls"),
            "{grant}: {refused}"
        );
    }
}

#[test]
fn a_session_holds_the_kinds_of_request_the_operator_granted() {
    // `net.methods` is held for a process as it is for a program; a narrowing of a
    // capability only a program could declare is refused, since a session has none.
    let authority = serve(4);
    let host = format!("net={authority}");
    let dir = sandbox("session-methods");
    let mut session = Session::new(
        RealHost::in_dir(&dir),
        config(&[host.as_str(), "net.methods=GET", "net.requests=5"]),
    )
    .expect("a session");
    let url = format!("http://{authority}/");
    assert!(session.get(&url, Vec::new()).is_ok());
    let refused = session
        .post(&url, "body", Vec::new())
        .expect_err("a POST was not granted");
    let CallError::Denied { message, grant } = refused else {
        panic!("expected a denial, got {refused:?}");
    };
    assert_eq!(
        message,
        "this run's grant of `Net` does not authorize `POST` requests (granted: GET)"
    );
    assert_eq!(grant.as_deref(), Some("--grant net.methods=GET,POST"));

    let refused = Session::new(NoWorld, config(&["Issues.repo=satchel/wyrd"]))
        .expect_err("nothing to narrow");
    assert!(refused.contains("a session has none"), "{refused}");
    let refused = Session::new(NoWorld, config(&["Issues.uses=3"])).expect_err("nothing to meter");
    assert!(refused.contains("a session has none"), "{refused}");
}

#[test]
fn requests_reach_only_granted_hosts_within_their_budget() {
    let dir = sandbox("libweft-net");
    let authority = serve(2);
    let mut granted = config(&[&format!("net={authority}")]);
    granted.net_requests = Some(2);
    let mut session = Session::new(RealHost::in_dir(&dir), granted).unwrap();
    // Another host is refused before anything is sent.
    let elsewhere = session
        .get("http://example.invalid/x", Vec::new())
        .unwrap_err();
    assert!(matches!(elsewhere, CallError::Denied { .. }), "{elsewhere}");

    let mut granted = config(&[&format!("net={authority}")]);
    granted.net_requests = Some(2);
    let mut session = Session::new(RealHost::in_dir(&dir), granted).unwrap();
    for _ in 0..2 {
        let response = session
            .get(&format!("http://{authority}/x"), Vec::new())
            .unwrap();
        assert_eq!((response.status, response.body.as_str()), (200, "ok"));
    }
    // The budget is spent: the third request is denied, and the session ends.
    let spent = session
        .get(&format!("http://{authority}/x"), Vec::new())
        .unwrap_err();
    assert!(matches!(spent, CallError::Denied { .. }), "{spent}");
    // A header a process may not set is refused before anything is sent.
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["net=*"])).unwrap();
    let framed = session
        .get(
            "http://127.0.0.1:9/x",
            vec![("Host".to_string(), "elsewhere".to_string())],
        )
        .unwrap_err();
    assert!(matches!(framed, CallError::Failed(_)), "{framed}");
}

#[test]
fn a_recorded_session_replays_call_for_call_and_runs_no_tool() {
    let dir = sandbox("libweft-replay");
    let grants = ["fs.read=data"];
    let mut out = Vec::new();
    let recorder =
        Recorder::start(RealHost::in_dir(&dir), &mut out, recording(&dir, &grants)).unwrap();
    let mut session = Session::new(recorder, config(&grants)).unwrap();
    let text = session.read("data/in.txt").unwrap();
    let mut ran = 0;
    let summary = session
        .tool("summarize", "{\"text\":\"hello\"}", &mut || {
            ran += 1;
            Ok(format!("{} chars", text.len()))
        })
        .unwrap();
    let path = session.env("PATH").unwrap();
    let now = session.now().unwrap();
    session.sleep(0).unwrap();
    let calls = session.calls();
    session
        .into_host()
        .finish(&Ok::<Run, RuntimeError>(ended(calls)))
        .unwrap();
    assert_eq!((ran, summary.as_str()), (1, "5 chars"));

    let journal = read(&String::from_utf8(out).unwrap()).unwrap();
    assert_eq!(
        journal.header.process.as_ref().map(|p| p.ceiling.len()),
        Some(CEILING.len()),
        "the journal states its ceiling"
    );

    // Replayed: the same answers, from the record, with no tool run and the files gone.
    fs::remove_file(dir.join("data/in.txt")).unwrap();
    let mut replayed = Session::new(Replay::new(&journal), config(&grants)).unwrap();
    assert_eq!(replayed.read("data/in.txt").unwrap(), "hello");
    let mut never = || -> Result<String, String> { panic!("a replay runs no tool") };
    assert_eq!(
        replayed
            .tool("summarize", "{\"text\":\"hello\"}", &mut never)
            .unwrap(),
        "5 chars"
    );
    assert_eq!(replayed.env("PATH").unwrap(), path);
    assert_eq!(replayed.now().unwrap(), now);
    replayed.sleep(0).unwrap();
    let calls = replayed.calls();
    assert_eq!(
        replayed
            .into_host()
            .finish(&Ok::<Run, RuntimeError>(ended(calls))),
        None
    );

    // A process that does something else parts from its record, and the session stops.
    let mut other = Session::new(Replay::new(&journal), config(&grants)).unwrap();
    let parted = other.read("data/b.txt").unwrap_err();
    assert!(matches!(parted, CallError::Stopped(_)), "{parted}");
    assert!(other
        .into_host()
        .finish(&Ok::<Run, RuntimeError>(ended(0)))
        .is_some());
}

#[test]
fn the_protocol_greets_with_its_ceiling_and_answers_line_by_line() {
    let dir = sandbox("libweft-protocol");
    let mut session = Session::new(RealHost::in_dir(&dir), config(&["fs.read=data"])).unwrap();
    let requests = [
        r#"{"id": 1, "op": "fs.read", "path": "data/in.txt"}"#,
        "not json",
        r#"{"id": 2, "op": "fs.delete", "path": "data/in.txt"}"#,
        r#"{"id": 3, "op": "fs.read"}"#,
        r#"{"id": 4, "op": "tool", "name": "shout", "args": {"text": "hi"}}"#,
        r#"{"id": 4, "op": "tool.result", "ok": "HI"}"#,
        r#"{"id": 5, "op": "tool", "name": "fails", "args": "x"}"#,
        r#"{"id": 5, "op": "tool.result", "err": "no such thing"}"#,
        r#"{"id": 6, "op": "close", "status": "ok", "value": "done"}"#,
    ];
    let mut input = Cursor::new(requests.join("\n") + "\n");
    let mut output = Vec::new();
    let ending = protocol::serve(
        &mut session,
        "live",
        "test-sdk 0.1",
        &mut input,
        &mut output,
    )
    .unwrap();
    assert_eq!(ending.status, "ok");
    assert_eq!(ending.value.as_deref(), Some("done"));
    assert_eq!(ending.id, Value::from(6));

    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines[0]["schema"], SCHEMA);
    assert_eq!(lines[0]["mode"], "live");
    assert_eq!(lines[0]["principal"], "agent:triage");
    assert_eq!(lines[0]["ceiling"].as_array().unwrap().len(), CEILING.len());
    assert_eq!(lines[1]["ok"], "hello");
    assert!(lines[2]["invalid"].is_string(), "{}", lines[2]);
    assert!(lines[3]["invalid"]
        .as_str()
        .unwrap()
        .contains("fs.read, fs.write"));
    assert!(lines[4]["invalid"].as_str().unwrap().contains("`path`"));
    assert_eq!(
        lines[5]["run"], true,
        "the process is asked to run its tool"
    );
    assert_eq!(
        (lines[6]["id"].clone(), lines[6]["ok"].clone()),
        (Value::from(4), Value::from("HI"))
    );
    assert_eq!(lines[7]["run"], true);
    assert_eq!(lines[8]["err"], "no such thing");
    assert_eq!(
        lines.len(),
        9,
        "close is answered by whoever finishes the journal"
    );
}

#[test]
fn a_session_that_never_closes_ends_in_error() {
    let dir = sandbox("libweft-eof");
    let mut session = Session::new(RealHost::in_dir(&dir), config(&[])).unwrap();
    let mut input = Cursor::new("{\"id\": 1, \"op\": \"clock.now\"}\n");
    let mut output = Vec::new();
    let ending = protocol::serve(&mut session, "live", "test", &mut input, &mut output).unwrap();
    assert_eq!(ending.status, "error");
    assert!(ending.id.is_null());
    assert!(ending.error.unwrap().contains("without closing"));
}

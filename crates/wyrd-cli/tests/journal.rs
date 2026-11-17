//! End-to-end tests of the journal (§13): the built `wyrd` binary records a run that
//! does real file and HTTP I/O, then verifies, shows, and replays it — with the server
//! stopped and the files gone. HTTP goes to a server on a loopback port, never the
//! public internet.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread::JoinHandle;
use std::time::Duration;

fn wyrd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
}

/// A fresh, empty directory for one test, beneath the build's temporary directory.
fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the sandbox");
    dir
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create directories");
    fs::write(path, text).expect("write the file");
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout should be JSON ({e}): {}", stdout(out)))
}

/// Serve exactly `count` requests on a loopback port, then close it. The handle gives
/// back the requests' text once the server has stopped.
fn serve_then_stop(count: usize, body: &'static str) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..count {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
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
            seen.push(String::from_utf8_lossy(&bytes).into_owned());
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
        seen // the listener drops here: the port is closed
    });
    (authority, handle)
}

/// A job that reads a file, calls a server with a credential from the environment,
/// prints a line, and writes a report.
fn job(authority: &str) -> String {
    format!(
        "module job
fn main(fs: Fs, net: Net) uses {{ io.fs.read, io.fs.write, io.net, io.print, env }} {{
    let names = fs.read(\"data/names.txt\").unwrap_or(\"\")
    let token = env.get(\"TOKEN\").unwrap_or(\"none\")
    let headers = Map.from([[\"authorization\", \"Bearer \" ++ token]])
    let remote = match net.get(\"http://{authority}/count\", headers: headers) {{
        Ok(response) -> response.body,
        Err(why) -> \"unreachable: \" ++ why,
    }}
    let report = \"names: \" ++ names.lines().len() ++ \", remote: \" ++ remote
    io.print(report)
    fs.write(\"out/report.txt\", report).is_ok()
}}
"
    )
}

/// Record the job in `dir`, against a server that stops once it has answered.
fn record_job(dir: &Path) -> (serde_json::Value, String) {
    put(&dir.join("data/names.txt"), "ada\nalan\ngrace\n");
    let (authority, server) = serve_then_stop(1, "42");
    put(&dir.join("job.wy"), &job(&authority));
    let out = wyrd()
        .current_dir(dir)
        .args(["run", "--json", "job.wy", "--record", "run.wyj"])
        .args(["--grant", "fs.read=data", "--grant", "fs.write=out"])
        .args(["--grant", &format!("net={authority}")])
        .args(["--env", "TOKEN=s3cret-value"])
        .output()
        .expect("spawn wyrd");
    let v = json(&out);
    assert_eq!(v["status"], "ok", "{v}");
    let requests = server.join().expect("the server thread");
    assert_eq!(requests.len(), 1, "one real request was made");
    assert!(
        requests[0].contains("Bearer s3cret-value"),
        "the credential was sent"
    );
    (v, authority)
}

#[test]
fn a_recorded_run_replays_with_the_server_stopped_and_the_files_deleted() {
    let dir = sandbox("journal-replay");
    let (recorded, _) = record_job(&dir);
    assert_eq!(
        recorded["output"],
        serde_json::json!(["names: 3, remote: 42"])
    );
    let journal = &recorded["journal"];
    assert_eq!(journal["path"], "run.wyj");
    assert_eq!(journal["events"], 7, "{journal}");
    assert_eq!(journal["head"].as_str().map(str::len), Some(64));

    // Nothing the run touched is left: the server stopped when it had answered, and
    // the data and the report are deleted.
    fs::remove_dir_all(dir.join("data")).unwrap();
    fs::remove_dir_all(dir.join("out")).unwrap();

    let out = wyrd()
        .current_dir(&dir)
        .args(["replay", "--json", "run.wyj"])
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success(), "{}", stdout(&out));
    let v = json(&out);
    assert_eq!(v["schema"], "wyrd.replay.v0");
    assert_eq!(v["status"], "replayed", "{v}");
    assert_eq!(v["output"], recorded["output"], "identical output");
    assert_eq!(v["value"], recorded["value"], "the same result");
    assert_eq!(v["interactions"]["recorded"], 7);
    assert_eq!(v["interactions"]["answered"], 7);
    assert_eq!(v["divergence"], serde_json::Value::Null);
    assert!(!dir.join("out").exists(), "a replay writes nothing");

    // For a person, the same.
    let out = wyrd()
        .current_dir(&dir)
        .args(["replay", "run.wyj"])
        .output()
        .expect("spawn wyrd");
    let text = stdout(&out);
    assert!(text.starts_with("names: 3, remote: 42\n"), "{text}");
    assert!(
        text.contains("replayed run.wyj: the same 7 interactions, output, and result"),
        "{text}"
    );
}

#[test]
fn flipping_one_byte_makes_verify_name_the_broken_record() {
    let dir = sandbox("journal-verify");
    record_job(&dir);
    let verify = |name: &str| {
        let out = wyrd()
            .current_dir(&dir)
            .args(["journal", "verify", "--json", name])
            .output()
            .expect("spawn wyrd");
        (out.status.success(), json(&out))
    };

    let (ok, v) = verify("run.wyj");
    assert!(ok);
    assert_eq!(v["schema"], "wyrd.journal.verify.v0");
    assert_eq!(v["ok"], true);
    assert_eq!(v["complete"], true);

    // One byte, in the middle of the HTTP event's record.
    let text = fs::read_to_string(dir.join("run.wyj")).unwrap();
    let line = text
        .lines()
        .position(|line| line.contains("\"op\":\"http\""))
        .expect("an http event");
    let offset: usize = text.lines().take(line).map(|l| l.len() + 1).sum::<usize>()
        + text.lines().nth(line).unwrap().len() / 2;
    let mut bytes = text.into_bytes();
    bytes[offset] ^= 0x01;
    fs::write(dir.join("flipped.wyj"), &bytes).unwrap();

    let (ok, v) = verify("flipped.wyj");
    assert!(!ok, "a broken journal fails verification");
    assert_eq!(v["ok"], false);
    assert_eq!(v["broken"]["line"], line + 1, "{v}");
    assert_eq!(v["broken"]["record"], line, "{v}");

    // A broken journal is not replayed.
    let out = wyrd()
        .current_dir(&dir)
        .args(["replay", "flipped.wyj"])
        .output()
        .expect("spawn wyrd");
    assert!(!out.status.success());
    assert!(stdout(&out).starts_with("not replayed: the journal is broken at record"));
}

#[test]
fn replaying_an_edited_program_names_the_definition_that_changed() {
    let dir = sandbox("journal-edit");
    let (_, authority) = record_job(&dir);
    let edited = job(&authority).replace("\"names: \"", "\"people: \"");
    put(&dir.join("edited.wy"), &edited);

    let out = wyrd()
        .current_dir(&dir)
        .args(["replay", "--json", "run.wyj", "--program", "edited.wy"])
        .output()
        .expect("spawn wyrd");
    assert_eq!(out.status.code(), Some(1), "a divergence is a failure");
    let v = json(&out);
    assert_eq!(v["status"], "diverged");
    let changed = &v["program"]["changed"];
    assert_eq!(changed.as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(changed[0]["name"], "main");
    assert_ne!(changed[0]["recorded"], changed[0]["now"]);
    // The report is written differently: the first place the runs part is the write.
    let divergence = &v["divergence"];
    assert_eq!(divergence["at"], "event 6", "{divergence}");
    // `names: 3, remote: 42` is 20 bytes; `people: 3, remote: 42` is 21.
    assert!(
        divergence["recorded"]
            .as_str()
            .unwrap()
            .starts_with("write 20 bytes ("),
        "{divergence}"
    );
    assert!(
        divergence["replayed"]
            .as_str()
            .unwrap()
            .starts_with("write 21 bytes to"),
        "{divergence}"
    );
    assert!(
        !divergence.to_string().contains(r"\\\\?\\"),
        "paths are shown as people write them: {divergence}"
    );
}

#[test]
fn show_tells_what_the_run_did_and_never_shows_a_secret() {
    let dir = sandbox("journal-show");
    record_job(&dir);

    let out = wyrd()
        .current_dir(&dir)
        .args(["journal", "show", "run.wyj"])
        .output()
        .expect("spawn wyrd");
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("granted  fs.read=data, fs.write=out, net=127.0.0.1:"),
        "{text}"
    );
    assert!(text.contains("env      TOKEN (given)"), "{text}");
    assert!(text.contains("Net.get `http://127.0.0.1:"), "{text}");
    // `fs` is minted first, as #0; `net` second, as #1.
    assert!(
        text.contains("under #1 `Net` granted for 127.0.0.1:"),
        "{text}"
    );
    assert!(text.contains("→ 200, body 2 bytes ("), "{text}");
    assert!(text.contains("ended ok, returning"), "{text}");

    let out = wyrd()
        .current_dir(&dir)
        .args(["journal", "show", "--json", "run.wyj"])
        .output()
        .expect("spawn wyrd");
    let v = json(&out);
    assert_eq!(v["schema"], "wyrd.journal.show.v0");
    assert_eq!(
        v["run"]["env"],
        serde_json::json!([{ "name": "TOKEN", "given": true }])
    );
    let http = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["op"] == "http")
        .expect("the request");
    assert_eq!(http["args"]["headers"]["secret"], true);

    // The value is in the journal, because a replay answers with it; it is in nothing
    // either face of `show` prints, nor is anything derived from it.
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    assert!(journal.contains("s3cret-value"));
    for printed in [text, stdout(&out)] {
        assert!(!printed.contains("s3cret"), "a secret was shown: {printed}");
        assert!(
            !printed.contains("Bearer"),
            "a secret header was shown: {printed}"
        );
    }
}

#[test]
fn a_journal_that_cannot_be_created_stops_the_run_before_it_starts() {
    let dir = sandbox("journal-unwritable");
    put(
        &dir.join("hello.wy"),
        "module hello\nfn main() uses { io.print } { io.print(\"hi\") }\n",
    );
    fs::create_dir_all(dir.join("taken")).unwrap();
    let out = wyrd()
        .current_dir(&dir)
        .args(["run", "hello.wy", "--record", "taken"])
        .output()
        .expect("spawn wyrd");
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    assert!(
        text.starts_with("not recorded: could not create the journal `taken`"),
        "{text}"
    );
    assert!(!text.contains("hi\n"), "the program did not run: {text}");
}

/// Answer one request, naming the account in a response header as some services do,
/// then close the port.
fn serve_once_naming_the_account(body: &'static str) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let handle = std::thread::spawn(move || {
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
        let reply = format!(
            "HTTP/1.1 200 OK\r\nX-Account-Id: acct-5150\r\nX-Request-Id: req-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    });
    (authority, handle)
}

#[test]
fn redact_writes_a_copy_fit_to_publish_that_replays_as_the_recording() {
    let dir = sandbox("journal-redact");
    put(&dir.join("data/names.txt"), "ada\nalan\n");
    let (authority, server) = serve_once_naming_the_account("42");
    put(&dir.join("job.wy"), &job(&authority));
    let recorded = wyrd()
        .current_dir(&dir)
        .args(["run", "--json", "job.wy", "--record", "run.wyj"])
        .args(["--grant", "fs.read=data", "--grant", "fs.write=out"])
        .args(["--grant", &format!("net={authority}")])
        .args(["--env", "TOKEN=t"])
        .output()
        .expect("spawn wyrd");
    assert_eq!(json(&recorded)["status"], "ok");
    server.join().expect("the server thread");
    assert!(fs::read_to_string(dir.join("run.wyj"))
        .unwrap()
        .contains("acct-5150"));

    let out = wyrd()
        .current_dir(&dir)
        .args([
            "journal",
            "redact",
            "run.wyj",
            "--json",
            "--out",
            "public.wyj",
        ])
        .args(["--drop-response-header", "X-Account-Id"])
        .output()
        .expect("spawn wyrd");
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let v = json(&out);
    assert_eq!(v["schema"], "wyrd.journal.redact.v0");
    assert_eq!(v["ok"], true);
    assert_eq!(
        (v["responses"].as_u64(), v["headers"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(
        v["dropped_response_headers"],
        serde_json::json!(["x-account-id"])
    );
    let public = fs::read_to_string(dir.join("public.wyj")).unwrap();
    assert!(
        !public.contains("acct-5150"),
        "the copy holds no trace of it"
    );
    assert!(public.contains("req-1"), "the other headers stay");

    // It verifies on its own, and says what it was derived from.
    let verified = json(
        &wyrd()
            .current_dir(&dir)
            .args(["journal", "verify", "--json", "public.wyj"])
            .output()
            .unwrap(),
    );
    assert_eq!(verified["ok"], true);
    assert_eq!(verified["derived_from"], v["from_head"]);
    assert_eq!(verified["head"], v["head"]);
    let shown = wyrd()
        .current_dir(&dir)
        .args(["journal", "show", "public.wyj"])
        .output()
        .unwrap();
    assert!(
        stdout(&shown).contains("derived from"),
        "{}",
        stdout(&shown)
    );

    // It replays as the recording does, with the server gone.
    let replayed = wyrd()
        .current_dir(&dir)
        .args(["replay", "public.wyj"])
        .output()
        .unwrap();
    assert_eq!(replayed.status.code(), Some(0), "{}", stdout(&replayed));
    assert!(
        stdout(&replayed).contains("the same"),
        "{}",
        stdout(&replayed)
    );

    // And nothing replaces a journal: the copy is left as it was.
    let again = wyrd()
        .current_dir(&dir)
        .args(["journal", "redact", "run.wyj", "--out", "public.wyj"])
        .args(["--drop-response-header", "x-request-id"])
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(1));
    assert!(
        stdout(&again).contains("exists already"),
        "{}",
        stdout(&again)
    );
    assert_eq!(fs::read_to_string(dir.join("public.wyj")).unwrap(), public);
}

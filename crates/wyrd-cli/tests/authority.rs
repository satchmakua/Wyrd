//! End-to-end tests of authority at the boundary (§9.4): the built `wyrd` binary, real
//! files, and real HTTP servers on loopback ports — never the public internet.
//!
//! The operator, not the program, decides what a run may touch. Each test runs a
//! program the way an operator would, and checks what it could and could not reach.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The binary. A run made from the crate's directory passes `--no-ledger`, so that no
/// ledger is written into the source tree (M28).
fn wyrd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
}

/// Absolute path to a file under `examples/`.
fn example(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/")).join(name)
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

/// Make `link` lead to the directory `target`: a symbolic link — or, on Windows,
/// where making one can need a privilege, a junction, which resolves the same way.
fn link_dir(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
            || Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|done| done.status.success())
    }
}

// --- A small HTTP server on a loopback port -------------------------------------------

struct Server {
    /// `127.0.0.1:<port>` — the host as a grant names it.
    authority: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.authority)
    }

    fn requests(&self) -> usize {
        self.requests
            .lock()
            .expect("no test panicked holding it")
            .len()
    }
}

/// Answer every request with whatever `respond` returns for the request's text.
fn serve(respond: impl Fn(&str) -> String + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    // The thread ends with the test process; it holds nothing that outlives it.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(request) = read_head(&mut stream) else {
                continue;
            };
            let reply = respond(&request);
            seen.lock()
                .expect("no test panicked holding it")
                .push(request);
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        }
    });
    Server {
        authority,
        requests,
    }
}

/// Read a request's head. The requests these tests make have no body.
fn read_head(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn reply(status: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out.push_str(body);
    out
}

// --- Files ------------------------------------------------------------------------------

#[test]
fn a_report_is_read_under_one_granted_root_and_written_under_another() {
    let dir = sandbox("report");
    let data = fs::read_to_string(example("data/observations.json")).expect("the example data");
    put(&dir.join("examples/data/observations.json"), &data);

    let out = wyrd()
        .current_dir(&dir)
        .arg("run")
        .arg(example("report.wy"))
        .args([
            "--grant",
            "fs.read=examples/data",
            "--grant",
            "fs.write=out",
        ])
        .output()
        .expect("spawn wyrd");
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(
        stdout(&out).contains("wrote out/report.txt"),
        "{}",
        stdout(&out)
    );
    let report = fs::read_to_string(dir.join("out/report.txt")).expect("the report was written");
    assert!(report.starts_with("observations: 4\n"), "{report}");
    assert!(report.contains("GEG  -1.0 C  wind 31 km/h\n"), "{report}");
    assert!(report.ends_with("coldest: GEG\n"), "{report}");

    // The report of a run says what it ran under.
    let out = wyrd()
        .current_dir(&dir)
        .args(["run", "--json"])
        .arg(example("report.wy"))
        .args([
            "--grant",
            "fs.read=examples/data",
            "--grant",
            "fs.write=out",
        ])
        .output()
        .expect("spawn wyrd");
    let v = json(&out);
    assert_eq!(v["schema"], "wyrd.run.v0");
    assert_eq!(v["status"], "ok");
    assert_eq!(
        v["grants"],
        serde_json::json!(["fs.read=examples/data", "fs.write=out"])
    );
    assert_eq!(v["clock"], "virtual");
}

#[test]
fn running_without_the_grant_is_refused_with_the_flag_that_is_missing() {
    let dir = sandbox("refused");
    let data = fs::read_to_string(example("data/observations.json")).expect("the example data");
    put(&dir.join("examples/data/observations.json"), &data);

    let out = wyrd()
        .current_dir(&dir)
        .args(["run", "--json"])
        .arg(example("report.wy"))
        .output()
        .expect("spawn wyrd");
    assert_eq!(out.status.code(), Some(1), "a refusal is a failure");
    let v = json(&out);
    assert_eq!(v["status"], "refused");
    let refusal = &v["refusals"][0];
    assert_eq!(refusal["code"], "W2108");
    assert_eq!(refusal["parameter"], "fs");
    assert_eq!(refusal["capability"], "Fs");
    assert_eq!(refusal["repair"]["flag"], "--grant fs=<path>");
    assert_eq!(
        refusal["repair"]["suggestions"],
        serde_json::json!(["--grant fs.write=out/report.txt"]),
        "the paths the program names are offered; granting them is the operator's call"
    );
    assert!(!dir.join("out").exists(), "the program never started");

    // The same refusal, for a person.
    let out = wyrd()
        .current_dir(&dir)
        .arg("run")
        .arg(example("report.wy"))
        .output()
        .expect("spawn wyrd");
    let text = stdout(&out);
    assert!(text.starts_with("not run"), "{text}");
    assert!(text.contains("error[W2108]"), "{text}");
    assert!(
        text.contains("repair: grant it when running: `--grant fs=<path>`"),
        "{text}"
    );
}

#[test]
fn a_refusal_names_the_hosts_the_program_names() {
    let dir = sandbox("refused-net");
    let script = dir.join("items.wy");
    put(
        &script,
        "module items\n\
         fn main(net: Net) uses { io.net } {\n\
             net.get(\"https://api.example.com/v1/\" ++ \"items\")\n\
         }\n",
    );
    let out = wyrd()
        .args(["run", "--json", "--no-ledger"])
        .arg(&script)
        .output()
        .expect("spawn wyrd");
    let v = json(&out);
    assert_eq!(v["status"], "refused");
    assert_eq!(v["refusals"][0]["repair"]["flag"], "--grant net=<host>");
    assert_eq!(
        v["refusals"][0]["repair"]["suggestions"],
        serde_json::json!(["--grant net=api.example.com"])
    );
}

#[test]
fn reading_outside_the_granted_root_is_denied_directly_through_dotdot_and_through_a_link() {
    let dir = sandbox("escape");
    put(&dir.join("data/in.txt"), "fine");
    put(&dir.join("secret.txt"), "the secret");
    // Built a component at a time: the Windows command that makes the link would read
    // a `/` in the path as a switch.
    assert!(
        link_dir(&dir.join("data").join("up"), &dir),
        "this platform should be able to make a directory link"
    );
    let read = |path: &str| {
        let script = dir.join("read.wy");
        let source = format!(
            "module read\n\
             fn main(fs: Fs) uses {{ io.fs.read, io.print }} {{\n\
                 match fs.read(\"{path}\") {{\n\
                     Ok(text) -> io.print(\"read: \" ++ text),\n\
                     Err(why) -> io.print(\"failed: \" ++ why),\n\
                 }}\n\
             }}\n"
        );
        put(&script, &source);
        wyrd()
            .current_dir(&dir)
            .args(["run", "--json"])
            .arg(&script)
            .args(["--grant", "fs.read=data"])
            .output()
            .expect("spawn wyrd")
    };

    // Inside the root: read. A missing file there is the program's to handle.
    let v = json(&read("data/in.txt"));
    assert_eq!(v["status"], "ok");
    assert_eq!(v["output"], serde_json::json!(["read: fine"]));
    let v = json(&read("data/nope.txt"));
    assert_eq!(v["output"], serde_json::json!(["failed: not found"]));

    // Outside it, however the path is spelled: stopped, with nothing read.
    let absolute = dir.join("secret.txt").to_string_lossy().replace('\\', "/");
    // The last is a network share on Windows, where merely asking whether such a path
    // exists contacts the server it names. It is refused as written, unasked.
    for path in [
        "secret.txt",
        "data/../secret.txt",
        "data/up/secret.txt",
        &absolute,
        "//attacker.invalid/share/secret.txt",
    ] {
        let out = read(path);
        assert_eq!(out.status.code(), Some(1), "{path}");
        let v = json(&out);
        assert_eq!(v["status"], "error", "{path}: {v}");
        let error = v["error"].as_str().expect("an error message");
        assert!(error.starts_with("capability denied"), "{path}: {error}");
        assert!(
            error.contains("does not authorize reading"),
            "{path}: {error}"
        );
        assert_eq!(
            v["output"],
            serde_json::json!([]),
            "{path}: nothing was read"
        );
        assert!(
            !stdout(&out).contains("the secret"),
            "{path}: the secret stayed put"
        );
        assert_eq!(
            v["repair"]["flag"],
            format!("--grant fs.read={path}"),
            "the denial names the grant that is missing"
        );
    }
}

// --- The network ------------------------------------------------------------------------

#[test]
fn an_http_get_reaches_a_granted_host_and_no_other() {
    let server = serve(|_| {
        reply(
            "200 OK",
            &[("Content-Type", "application/json")],
            "{\"items\":[1,2,3]}",
        )
    });
    let fetch = |grant: &str| {
        wyrd()
            .args(["run", "--no-ledger"])
            .arg(example("fetch.wy"))
            .args(["--grant", grant, "--env"])
            .arg(format!("FEED_URL={}", server.url("/feed")))
            .output()
            .expect("spawn wyrd")
    };

    let out = fetch(&format!("net={}", server.authority));
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("status: 200"), "{text}");
    assert!(text.contains("type:   application/json"), "{text}");
    assert!(text.contains("json:   {\"items\":[1,2,3]}"), "{text}");
    assert_eq!(server.requests(), 1);

    // Granted some other host: denied, and the server never hears of it.
    let out = fetch("net=example.com");
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("capability denied"), "{text}");
    assert!(
        text.contains(&format!("grant it: `--grant net={}`", server.authority)),
        "the denial names the grant that is missing: {text}"
    );
    assert_eq!(server.requests(), 1, "nothing more was sent");
}

#[test]
fn a_redirect_to_a_host_that_was_not_granted_is_refused() {
    let second = serve(|_| reply("200 OK", &[], "arrived"));
    let onward = second.url("/next");
    let first = serve(move |_| reply("302 Found", &[("Location", &onward)], ""));
    let fetch = |grants: &[String]| {
        let mut command = wyrd();
        command
            .args(["run", "--no-ledger"])
            .arg(example("fetch.wy"));
        for grant in grants {
            command.args(["--grant", grant]);
        }
        command
            .arg("--env")
            .arg(format!("FEED_URL={}", first.url("/start")))
            .output()
            .expect("spawn wyrd")
    };

    // A granted host cannot send the request on to one that was not.
    let out = fetch(&[format!("net={}", first.authority)]);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(&format!("grant it: `--grant net={}`", second.authority)),
        "{text}"
    );
    assert_eq!(second.requests(), 0, "the second host was never contacted");

    let both = [
        format!("net={}", first.authority),
        format!("net={}", second.authority),
    ];
    let out = fetch(&both);
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("text:   arrived"), "{text}");
    assert_eq!(second.requests(), 1);
}

#[test]
fn the_broker_example_runs_offline_and_refuses_the_wider_reach() {
    let out = wyrd()
        .args(["run", "--no-ledger"])
        .arg(example("broker.wy"))
        .args(["--grant", "net=*"])
        .output()
        .expect("spawn wyrd");
    let text = stdout(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "the second request is denied: {text}"
    );
    assert!(text.contains("narrowed grant: 12 C at PDX"), "{text}");
    assert!(
        text.contains("does not authorize host `evil.example`"),
        "{text}"
    );
    assert!(
        !text.contains("repair:"),
        "the program narrowed itself; no grant would change that: {text}"
    );
}

// --- The environment and the clock --------------------------------------------------------

#[test]
fn the_environment_and_the_clock_are_virtual_unless_the_operator_says_otherwise() {
    let dir = sandbox("ambient");
    let script = dir.join("ambient.wy");
    put(
        &script,
        "module ambient\n\
         fn main() uses { env, clock, io.print } {\n\
             io.print(env.get(\"WYRD_TEST_SECRET\").is_some())\n\
             io.print(env.get(\"WYRD_TEST_MODE\"))\n\
             io.print(clock.now() > 1600000000000)\n\
         }\n",
    );
    let run = |flags: &[&str]| {
        let out = wyrd()
            .env("WYRD_TEST_SECRET", "hunter2")
            .args(["run", "--json", "--no-ledger"])
            .arg(&script)
            .args(flags)
            .output()
            .expect("spawn wyrd");
        (json(&out), stdout(&out))
    };

    // Set in the real environment, and not named by the operator: it does not exist.
    let (v, _) = run(&[]);
    assert_eq!(v["output"], serde_json::json!(["false", "None", "false"]));
    assert_eq!(v["env"], serde_json::json!([]));

    let (v, text) = run(&[
        "--env",
        "WYRD_TEST_SECRET",
        "--env",
        "WYRD_TEST_MODE=test",
        "--real-clock",
    ]);
    assert_eq!(
        v["output"],
        serde_json::json!(["true", "Some(\"test\")", "true"])
    );
    assert_eq!(v["clock"], "real");
    // The report names the variables and never their values: a value may be a secret.
    assert_eq!(
        v["env"],
        serde_json::json!(["WYRD_TEST_MODE", "WYRD_TEST_SECRET"])
    );
    assert!(!text.contains("hunter2"), "{text}");
}

#[test]
fn a_malformed_flag_says_what_one_looks_like() {
    let out = wyrd()
        .arg("run")
        .arg(example("wordfreq.wy"))
        .args(["--grant", "disk=/"])
        .output()
        .expect("spawn wyrd");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("`disk` is not a kind of grant"), "{stderr}");
    assert!(stderr.contains("fs.read=<path>"), "{stderr}");
}

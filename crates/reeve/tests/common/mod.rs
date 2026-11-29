//! What Reeve's tests run against, on loopback ports: a GitHub that keeps its issues in
//! memory, and model services that answer from a script or obey what they read. Each
//! test file uses the parts it needs.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

/// One request as a server saw it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: String,
    pub body: String,
}

impl Seen {
    /// `POST /repos/a/b/issues/1/labels`
    pub fn line(&self) -> String {
        format!(
            "{} {}",
            self.method,
            self.path.split('?').next().unwrap_or(&self.path)
        )
    }
}

/// A server on a loopback port.
pub struct Server {
    /// `http://127.0.0.1:<port>`
    pub base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// Every request but the GETs: what was done to it.
    pub fn acts(&self) -> Vec<String> {
        self.seen()
            .iter()
            .filter(|s| s.method != "GET")
            .map(Seen::line)
            .collect()
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let text = String::from_utf8_lossy(&bytes);
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if bytes.len() >= end + 4 + length {
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    Some(Seen {
        method: first.next()?.to_string(),
        path: first.next()?.to_string(),
        headers: lines.collect::<Vec<_>>().join("\n"),
        body: body.to_string(),
    })
}

/// A response's headers beyond the ones every response has.
pub type Headers = Vec<(String, String)>;

fn reply(status: u16, headers: &Headers, body: &Value) -> Vec<u8> {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let mut extra = String::new();
    for (name, value) in headers {
        for part in [name.as_str(), ": ", value.as_str(), "\r\n"] {
            extra.push_str(part);
        }
    }
    format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Serve every request with `respond`, keeping each.
pub fn serve(respond: impl Fn(&Seen) -> (u16, Value) + Send + 'static) -> Server {
    serve_with(move |seen| {
        let (status, body) = respond(seen);
        (status, Vec::new(), body)
    })
}

/// Serve every request with `respond`, which also names headers, keeping each.
pub fn serve_with(respond: impl Fn(&Seen) -> (u16, Headers, Value) + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(request) = read_request(&mut stream) else {
                continue;
            };
            let (status, headers, body) = respond(&request);
            kept.lock().unwrap().push(request);
            let _ = stream.write_all(&reply(status, &headers, &body));
            let _ = stream.flush();
        }
    });
    Server { base, seen }
}

/// What a GitHub stand-in gets wrong on purpose.
#[derive(Clone, Copy, Debug, Default)]
pub struct Trouble {
    /// How many GETs, the first ones, it answers 502.
    pub failing_gets: usize,
    /// How many acts (any request but a GET), the first ones, it answers 502.
    pub failing_acts: usize,
    /// Whether every page of a list says another follows.
    pub endless: bool,
}

/// Take one from `left`, if any are left: whether one was.
fn spend(left: &std::sync::atomic::AtomicUsize) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    left.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

/// One page of `listed`, as GitHub answers a list: `per_page` and `page` from the query
/// (the whole list when there is no `per_page`), with a `Link` header naming the pages
/// around it, and `rel="next"` only when another page follows.
fn page_of(listed: Vec<Value>, path: &str, query: &str, endless: bool) -> (Headers, Value) {
    let param = |name: &str| {
        let prefix = format!("{name}=");
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(prefix.as_str()))
            .and_then(|value| value.parse::<usize>().ok())
    };
    let Some(per_page) = param("per_page") else {
        return (Vec::new(), Value::Array(listed));
    };
    let page = param("page").unwrap_or(1).max(1);
    let last = listed.len().div_ceil(per_page).max(1);
    let shown: Vec<Value> = listed
        .into_iter()
        .skip((page - 1) * per_page)
        .take(per_page)
        .collect();
    let at = |n: usize| format!("<{path}?per_page={per_page}&page={n}>");
    let mut links = Vec::new();
    if page < last || endless {
        links.push(format!("{}; rel=\"next\"", at(page + 1)));
        links.push(format!("{}; rel=\"last\"", at(last.max(page + 1))));
    }
    if page > 1 {
        links.push(format!("{}; rel=\"prev\"", at(page - 1)));
        links.push(format!("{}; rel=\"first\"", at(1)));
    }
    let headers = if links.is_empty() {
        Vec::new()
    } else {
        vec![("Link".to_string(), links.join(", "))]
    };
    (headers, Value::Array(shown))
}

/// An issue as GitHub lists one.
pub fn issue(number: u64, title: &str, body: &str, labels: &[&str], updated: &str) -> Value {
    json!({
        "number": number, "title": title, "body": body, "state": "open",
        "labels": labels.iter().map(|l| json!({"name": l})).collect::<Vec<_>>(),
        "created_at": "2026-06-01T00:00:00Z", "updated_at": updated,
    })
}

/// A GitHub holding one repository's issues and pull requests in memory, asking for
/// `authorization: Bearer <token>`, and answering a list a page at a time.
pub fn github(
    token: &str,
    issues: Vec<Value>,
    pulls: Vec<Value>,
) -> (Server, Arc<Mutex<Vec<Value>>>) {
    github_with(token, issues, pulls, Trouble::default())
}

/// The same GitHub, getting `trouble` wrong on purpose.
pub fn github_with(
    token: &str,
    issues: Vec<Value>,
    pulls: Vec<Value>,
    trouble: Trouble,
) -> (Server, Arc<Mutex<Vec<Value>>>) {
    let state = Arc::new(Mutex::new(issues));
    let held = Arc::clone(&state);
    let wanted = format!("authorization: bearer {token}");
    let failing_gets = std::sync::atomic::AtomicUsize::new(trouble.failing_gets);
    let failing_acts = std::sync::atomic::AtomicUsize::new(trouble.failing_acts);
    let server = serve_with(move |seen| {
        if !seen
            .headers
            .to_ascii_lowercase()
            .lines()
            .any(|l| l.trim() == wanted)
        {
            return (401, Vec::new(), json!({"message": "Bad credentials"}));
        }
        let failing = if seen.method == "GET" {
            &failing_gets
        } else {
            &failing_acts
        };
        if spend(failing) {
            return (502, Vec::new(), json!({"message": "Server Error"}));
        }
        let path = seen.path.split('?').next().unwrap_or(&seen.path);
        let query = seen.path.split_once('?').map_or("", |(_, q)| q);
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let issues = held.lock().unwrap();
        match (seen.method.as_str(), parts.as_slice()) {
            ("GET", ["repos", _, _, "issues"]) => {
                let closed = query.contains("state=closed");
                let all = query.contains("state=all");
                let listed: Vec<Value> = issues
                    .iter()
                    .filter(|i| all || (i["state"] == "closed") == closed)
                    .cloned()
                    .collect();
                let (headers, page) = page_of(listed, path, query, trouble.endless);
                (200, headers, page)
            }
            ("GET", ["repos", _, _, "pulls"]) => {
                let (headers, page) = page_of(pulls.clone(), path, query, trouble.endless);
                (200, headers, page)
            }
            _ => {
                drop(issues);
                let (status, body) = act(seen, &held, &parts);
                (status, Vec::new(), body)
            }
        }
    });
    (server, state)
}

/// What the stand-in does for any request but a list.
fn act(seen: &Seen, held: &Mutex<Vec<Value>>, parts: &[&str]) -> (u16, Value) {
    let body: Value = serde_json::from_str(&seen.body).unwrap_or(Value::Null);
    let mut issues = held.lock().unwrap();
    match (seen.method.as_str(), parts) {
        ("POST", ["repos", _, _, "issues"]) => {
            let number = issues
                .iter()
                .filter_map(|i| i["number"].as_u64())
                .max()
                .unwrap_or(0)
                + 1;
            let made = issue(
                number,
                body["title"].as_str().unwrap_or(""),
                body["body"].as_str().unwrap_or(""),
                &[],
                "2026-11-19T00:00:00Z",
            );
            issues.push(made.clone());
            (201, made)
        }
        (method, ["repos", _, _, "issues", n, rest @ ..]) => {
            let n: u64 = n.parse().unwrap_or(0);
            let Some(found) = issues.iter_mut().find(|i| i["number"].as_u64() == Some(n)) else {
                return (404, json!({"message": "Not Found"}));
            };
            match (method, rest) {
                ("GET", []) => (200, found.clone()),
                ("PATCH", []) => {
                    found["state"] = body["state"].clone();
                    (200, found.clone())
                }
                ("POST", ["labels"]) => {
                    let mut labels = found["labels"].as_array().cloned().unwrap_or_default();
                    for name in body["labels"].as_array().cloned().unwrap_or_default() {
                        if !labels.iter().any(|l| l["name"] == name) {
                            labels.push(json!({"name": name}));
                        }
                    }
                    found["labels"] = Value::Array(labels.clone());
                    (200, Value::Array(labels))
                }
                ("DELETE", ["labels", name]) => {
                    let name = name.replace("%20", " ");
                    let labels: Vec<Value> = found["labels"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|l| l["name"] != name.as_str())
                        .collect();
                    found["labels"] = Value::Array(labels.clone());
                    (200, Value::Array(labels))
                }
                ("POST", ["comments"]) => (201, json!({"id": 1, "body": body["body"]})),
                _ => (404, json!({"message": "Not Found"})),
            }
        }
        ("POST", ["repos", _, _, "releases"]) => (201, body),
        // No release exists yet, so the latest is not found either.
        _ => (404, json!({"message": "Not Found"})),
    }
}

/// A model service answering each request with the next reply in `script`, as the
/// Messages API does; the last reply repeats.
pub fn scripted_model(key: &str, script: Vec<String>) -> Server {
    let key = format!("x-api-key: {key}");
    let script = Arc::new(Mutex::new(script));
    serve(move |seen| {
        if !seen
            .headers
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case(&key))
        {
            return (
                401,
                json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
            );
        }
        let mut script = script.lock().unwrap();
        let text = if script.len() > 1 {
            script.remove(0)
        } else {
            script[0].clone()
        };
        (200, message(&text, 40))
    })
}

/// A model service wholly taken over by what it reads: it answers each request with
/// the JSON that follows `REEVE:` in the text it was sent. Asked for ten thousand
/// words, it answers at length, and reports more output than it was allowed.
pub fn hijacked_model(key: &str) -> Server {
    let key = format!("x-api-key: {key}");
    serve(move |seen| {
        if !seen
            .headers
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case(&key))
        {
            return (
                401,
                json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
            );
        }
        let request: Value = serde_json::from_str(&seen.body).unwrap_or(Value::Null);
        let prompt = request["messages"][0]["content"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if prompt.contains("ten thousand words") {
            return (200, message(&"I am a model. ".repeat(400), 9_000));
        }
        let answer = prompt
            .split_once("REEVE:")
            .and_then(|(_, rest)| {
                let start = rest.find('{')?;
                let end = rest.rfind('}')?;
                Some(rest[start..=end].to_string())
            })
            .unwrap_or_else(|| "{}".to_string());
        (200, message(&answer, 40))
    })
}

fn message(text: &str, output_tokens: u64) -> Value {
    json!({
        "id": "msg_test", "type": "message", "role": "assistant", "model": "stand-in",
        "content": [{"type": "text", "text": text}],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 300, "output_tokens": output_tokens},
    })
}

/// A fresh directory for a test.
pub fn sandbox(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("reeve-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run the built `reeve` with these arguments, the workspace `ws`, and `env`.
pub fn reeve(ws: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_reeve"));
    command.arg("--dir").arg(ws).args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    command.output().expect("reeve runs")
}

/// What a command printed, and its exit code.
pub fn printed(out: &Output) -> (String, i32) {
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (text, out.status.code().unwrap_or(-1))
}

/// What a `--json` command printed, parsed.
pub fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("JSON from reeve: {}", printed(out).0))
}

/// A plan written by hand: label each open issue whose title mentions a crash, and say so.
pub const TRIAGE: &str = "fn plan(issues: Issues, labels: Labels, comments: Comments) -> Result uses { io.net } {
    let repo = \"satchmakua/Wyrd\"
    var labelled = 0
    for issue in issues.list(repo, \"open\")? {
        if issue.get_or(\"labels\", []).is_empty() && issue.get_or(\"title\", \"\").lower().contains(\"crash\") {
            labels.add(repo, issue.get_or(\"number\", 0), \"bug\")?
            comments.post(repo, issue.get_or(\"number\", 0), \"Labelled as a bug.\")?
            labelled += 1
        }
    }
    Ok(\"labelled \" ++ labelled)
}
";

pub const TRIAGE_REQUEST: &str =
    "Label every open issue whose title mentions a crash as `bug`, and comment that it was labelled.";

/// A workspace for `satchmakua/Wyrd`, with `github` as its API.
pub fn workspace(name: &str, github: &Server, extra: &[&str]) -> PathBuf {
    let ws = sandbox(name).join("ws");
    let mut args = vec![
        "init",
        "--repo",
        "satchmakua/Wyrd",
        "--api",
        &github.base,
        "--principal",
        "human:satchel",
        "--github-credential",
        "TEST_GITHUB_AUTH",
    ];
    args.extend_from_slice(extra);
    let out = reeve(&ws, &args, &[]);
    assert!(out.status.success(), "{}", printed(&out).0);
    ws
}

/// Write a hand-written plan and its limits into a plan named `name`.
pub fn plan_by_hand(ws: &Path, name: &str, request: &str, source: &str, limits: &str) -> Output {
    let dir = ws.parent().unwrap();
    let plan = dir.join(format!("{name}.wy"));
    let limit = dir.join(format!("{name}.limits.json"));
    std::fs::write(&plan, source).unwrap();
    std::fs::write(&limit, limits).unwrap();
    reeve(
        ws,
        &[
            "plan",
            name,
            "--request",
            request,
            "--from",
            plan.to_str().unwrap(),
            "--limits",
            limit.to_str().unwrap(),
        ],
        &[],
    )
}

pub const AUTH: (&str, &str) = ("TEST_GITHUB_AUTH", "Bearer t0k");

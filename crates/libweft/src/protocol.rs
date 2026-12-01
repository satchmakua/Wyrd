//! A session over JSON lines, `wyrd.session.v0`: how a process in any language drives
//! one (§15.4). The session speaks first — a greeting naming the schema, the mode
//! (`live`, `record`, or `replay`), who it acts as, and [`crate::CEILING`] — and then
//! each line in is one request and each line out one answer.
//!
//! ```text
//! → {"id": 1, "op": "fs.read", "path": "data/in.txt"}
//! ← {"id": 1, "ok": "…the file's text…"}
//! ```
//!
//! Requests: `fs.read` / `fs.list` / `fs.exists` `{path}`, `fs.write` `{path, text}`,
//! `net.get` `{url, headers?}`, `net.post` `{url, body, headers?}` (headers an object of
//! names to values), `env.get` `{name}`, `clock.now`, `clock.sleep` `{ms}`, `tool`
//! `{name, args}`, `cite` `{path, kind}` (answered `{size, blake3, sha256}`, M31.6), and
//! `close` `{status, value?, error?}`.
//!
//! Answers: `{"id", "ok": …}`; `{"id", "err": "…"}` for a failure the world answered,
//! which the process may handle; `{"id", "denied": {"message", "grant"}}` for a call the
//! broker refused, after which the session has stopped; `{"id", "stopped": "…"}` once it
//! has; and `{"id", "invalid": "…"}` for a request that is not one.
//!
//! A tool call has two steps when it runs. The session answers `{"id", "run": true}`,
//! the process runs its tool and sends `{"id", "op": "tool.result", "ok": "…"}` (or
//! `"err"`), and the session answers the call. Replayed, the record answers at once and
//! nothing is asked to run.
//!
//! `close` ends the session. Its answer comes from whoever finishes the session's
//! journal — the recording's head, or whether a replay matched — so [`serve`] returns
//! what the process said in an [`Ending`] rather than answering it.

use std::io::{self, BufRead, Write};

use serde_json::{json, Map, Value};
use wyrd_eval::Host;

use crate::{CallError, Session, CEILING};

/// The schema every session speaks.
pub const SCHEMA: &str = "wyrd.session.v0";

/// How a process said its session ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ending {
    /// The `close` request's id, to answer it by; `null` if the process never closed.
    pub id: Value,
    /// `ok` or `error`.
    pub status: String,
    /// What the process returned, as text, when it ended well.
    pub value: Option<String>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// The greeting a session opens with.
#[must_use]
pub fn greeting(mode: &str, sdk: &str, principal: &str) -> Value {
    let ceiling: Vec<Value> = CEILING
        .iter()
        .map(|(guarantee, granularity)| json!({ "guarantee": guarantee, "granularity": granularity }))
        .collect();
    json!({
        "schema": SCHEMA,
        "mode": mode,
        "sdk": sdk,
        "principal": principal,
        "ceiling": ceiling,
    })
}

/// Serve `session` until the process closes it or its input ends: the greeting, then
/// one answer per request.
///
/// # Errors
///
/// Returns an error writing an answer or reading a request.
pub fn serve<H: Host, R: BufRead, W: Write>(
    session: &mut Session<H>,
    mode: &str,
    sdk: &str,
    input: &mut R,
    output: &mut W,
) -> io::Result<Ending> {
    let principal = session.principal().to_string();
    send(output, &greeting(mode, sdk, &principal))?;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(Ending {
                id: Value::Null,
                status: "error".to_string(),
                value: None,
                error: Some("the process ended without closing its session".to_string()),
            });
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request @ Value::Object(_)) = serde_json::from_str::<Value>(line.trim()) else {
            let answer =
                json!({ "id": null, "invalid": "a request is one JSON object on one line" });
            send(output, &answer)?;
            continue;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let op = request
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if op == "close" {
            let text = |key: &str| request.get(key).and_then(Value::as_str).map(str::to_string);
            return Ok(Ending {
                id,
                status: text("status").unwrap_or_else(|| "ok".to_string()),
                value: text("value"),
                error: text("error"),
            });
        }
        let answer = match op {
            "tool" => tool(session, &request, &id, input, output)?,
            _ => call(session, op, &request),
        };
        let mut answer = match answer {
            Answer::Ok(value) => json!({ "ok": value }),
            Answer::Err(error) => match error {
                CallError::Failed(why) => json!({ "err": why }),
                CallError::Denied { message, grant } => {
                    json!({ "denied": { "message": message, "grant": grant } })
                }
                CallError::Stopped(why) => json!({ "stopped": why }),
            },
            Answer::Invalid(why) => json!({ "invalid": why }),
        };
        answer["id"] = id;
        send(output, &answer)?;
    }
}

/// What one request came to.
enum Answer {
    Ok(Value),
    Err(CallError),
    Invalid(String),
}

impl<T: Into<Value>> From<Result<T, CallError>> for Answer {
    fn from(result: Result<T, CallError>) -> Self {
        match result {
            Ok(value) => Answer::Ok(value.into()),
            Err(error) => Answer::Err(error),
        }
    }
}

/// Every request but a tool call and `close`.
fn call<H: Host>(session: &mut Session<H>, op: &str, request: &Value) -> Answer {
    let text = |key: &str| request.get(key).and_then(Value::as_str);
    let needs = |key: &str| Answer::Invalid(format!("`{op}` needs `{key}`, as text"));
    match op {
        "fs.read" => match text("path") {
            Some(path) => session.read(path).into(),
            None => needs("path"),
        },
        "fs.write" => match (text("path"), text("text")) {
            (Some(path), Some(contents)) => {
                session.write(path, contents).map(|()| Value::Null).into()
            }
            (None, _) => needs("path"),
            (_, None) => needs("text"),
        },
        "fs.list" => match text("path") {
            Some(path) => session.list(path).into(),
            None => needs("path"),
        },
        "fs.exists" => match text("path") {
            Some(path) => session.exists(path).into(),
            None => needs("path"),
        },
        "net.get" | "net.post" => {
            let Some(url) = text("url") else {
                return needs("url");
            };
            let headers = match headers(request.get("headers")) {
                Ok(headers) => headers,
                Err(why) => return Answer::Invalid(why),
            };
            let response = if op == "net.post" {
                let Some(body) = text("body") else {
                    return needs("body");
                };
                session.post(url, body, headers)
            } else {
                session.get(url, headers)
            };
            response
                .map(|response| {
                    json!({
                        "status": response.status,
                        "headers": response.headers,
                        "body": response.body,
                    })
                })
                .into()
        }
        "env.get" => match text("name") {
            Some(name) => session.env(name).into(),
            None => needs("name"),
        },
        "clock.now" => session.now().into(),
        "clock.sleep" => match request.get("ms").and_then(Value::as_u64) {
            Some(ms) => session.sleep(ms).map(|()| Value::Null).into(),
            None => Answer::Invalid("`clock.sleep` needs `ms`, a whole number".to_string()),
        },
        "cite" => match (text("path"), text("kind")) {
            (Some(path), Some(kind)) => session
                .cite(path, kind)
                .map(|evidence| {
                    json!({
                        "size": evidence.size,
                        "blake3": evidence.blake3,
                        "sha256": evidence.sha256,
                    })
                })
                .into(),
            (None, _) => needs("path"),
            (_, None) => needs("kind"),
        },
        "" => Answer::Invalid("a request needs an `op`".to_string()),
        other => Answer::Invalid(format!(
            "`{other}` is not an operation a session answers; it answers fs.read, fs.write, \
             fs.list, fs.exists, net.get, net.post, env.get, clock.now, clock.sleep, tool, \
             cite, and close"
        )),
    }
}

/// Request headers: an object of names to text values.
fn headers(value: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, value)| match value.as_str() {
                Some(value) => Ok((name.clone(), value.to_string())),
                None => Err(format!("the `{name}` header's value has to be text")),
            })
            .collect(),
        Some(_) => Err("`headers` is an object of names to values".to_string()),
    }
}

/// A tool call: asks the process to run its tool when the host would run it, and
/// answers from the record when the host is a replay.
fn tool<H: Host, R: BufRead, W: Write>(
    session: &mut Session<H>,
    request: &Value,
    id: &Value,
    input: &mut R,
    output: &mut W,
) -> io::Result<Answer> {
    let Some(name) = request.get("name").and_then(Value::as_str) else {
        return Ok(Answer::Invalid("`tool` needs `name`, as text".to_string()));
    };
    let args = match request.get("args") {
        Some(Value::String(args)) => args.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    };
    // The process's answer comes back through the session's input; an I/O failure on
    // the way is kept and returned once the session is done with the call.
    let mut broken: Option<io::Error> = None;
    let mut run = || -> Result<String, String> {
        let asked = json!({ "id": id, "run": true });
        if let Err(error) = send(output, &asked) {
            broken = Some(error);
            return Err("the process could not be asked to run its tool".to_string());
        }
        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) => Err("the process ended before answering its tool call".to_string()),
            Ok(_) => tool_result(&line, id),
            Err(error) => {
                let why = format!("the process's answer could not be read: {error}");
                broken = Some(error);
                Err(why)
            }
        }
    };
    let answer = session.tool(name, &args, &mut run);
    if let Some(error) = broken {
        return Err(error);
    }
    Ok(answer.into())
}

/// The process's answer to a tool it was asked to run.
fn tool_result(line: &str, id: &Value) -> Result<String, String> {
    let Ok(Value::Object(result)) = serde_json::from_str::<Value>(line.trim()) else {
        return Err("the tool's result was not one JSON object on one line".to_string());
    };
    if result.get("op").and_then(Value::as_str) != Some("tool.result")
        || result.get("id") != Some(id)
    {
        return Err("the process answered something other than the tool's result".to_string());
    }
    answer_of(&result)
}

fn answer_of(result: &Map<String, Value>) -> Result<String, String> {
    match (result.get("ok"), result.get("err")) {
        (Some(Value::String(ok)), None) => Ok(ok.clone()),
        (Some(ok), None) => Ok(ok.to_string()),
        (None, Some(err)) => Err(err.as_str().map_or_else(|| err.to_string(), str::to_string)),
        _ => Err("a tool's result has `ok` or `err`".to_string()),
    }
}

/// One line out, flushed: the process may be waiting on it.
fn send<W: Write>(output: &mut W, value: &Value) -> io::Result<()> {
    writeln!(output, "{value}")?;
    output.flush()
}

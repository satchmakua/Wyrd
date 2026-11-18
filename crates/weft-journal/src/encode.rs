//! How host calls and the world's answers are written into events, and read back.
//!
//! Recording and replay build an event's arguments with the same code, so a replay
//! can compare the call it is asked to make with the recorded one exactly: the same
//! operation, on the same paths and URLs, with payloads of the same hashes.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use wyrd_eval::{HttpRequest, HttpResponse, Provenance};

use crate::chain::{blob_hash, short};
use crate::{Event, Journal};

/// One host call, with its arguments.
pub(crate) enum Call<'a> {
    Resolve(&'a str),
    Read(&'a Path),
    Write(&'a Path, &'a str),
    List(&'a Path),
    Exists(&'a Path),
    Http(&'a HttpRequest),
    Env(&'a str),
    Clock,
    Sleep(u64),
    Tool { name: &'a str, args: &'a str },
}

/// Where a call's payloads go: a recording stores them, a replay needs only their
/// hashes.
pub(crate) trait Payloads {
    /// Store `text` (or not) and return the hash it is referred to by.
    fn put(&mut self, text: &str, secret: bool) -> String;
}

/// Payloads by hash only, stored nowhere.
pub(crate) struct HashOnly;

impl Payloads for HashOnly {
    fn put(&mut self, text: &str, _secret: bool) -> String {
        blob_hash(text)
    }
}

/// A path as the journal writes it.
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Call<'_> {
    /// The operation's name in an event.
    pub(crate) fn op(&self) -> &'static str {
        match self {
            Call::Resolve(_) => "fs.resolve",
            Call::Read(_) => "fs.read",
            Call::Write(..) => "fs.write",
            Call::List(_) => "fs.list",
            Call::Exists(_) => "fs.exists",
            Call::Http(_) => "http",
            Call::Env(_) => "env",
            Call::Clock => "clock",
            Call::Sleep(_) => "sleep",
            Call::Tool { .. } => "tool",
        }
    }

    /// The call's arguments, payloads by hash.
    pub(crate) fn args(&self, payloads: &mut dyn Payloads) -> Value {
        match self {
            Call::Resolve(path) => json!({ "path": path }),
            Call::Read(real) | Call::List(real) | Call::Exists(real) => {
                json!({ "real": path_text(real) })
            }
            Call::Write(real, text) => {
                json!({ "real": path_text(real), "text": payloads.put(text, false) })
            }
            Call::Http(request) => {
                // The headers a program sends can carry its credentials.
                let headers = serde_json::to_string(&request.headers).unwrap_or_default();
                json!({
                    "method": request.method,
                    "url": request.url,
                    "headers": payloads.put(&headers, true),
                    "body": request.body.as_deref().map(|body| payloads.put(body, false)),
                })
            }
            Call::Env(name) => json!({ "name": name }),
            Call::Clock => json!({}),
            Call::Sleep(ms) => json!({ "ms": ms }),
            Call::Tool { name, args } => {
                json!({ "name": name, "args": payloads.put(args, false) })
            }
        }
    }

    /// The call in words, for a divergence.
    pub(crate) fn describe(&self) -> String {
        let shown = |real: &Path| plain(&path_text(real)).to_string();
        match self {
            Call::Resolve(path) => format!("resolve `{path}`"),
            Call::Read(real) => format!("read {}", shown(real)),
            Call::Write(real, text) => {
                format!("write {} bytes to {}", text.len(), shown(real))
            }
            Call::List(real) => format!("list {}", shown(real)),
            Call::Exists(real) => format!("check whether {} exists", shown(real)),
            Call::Http(request) => format!("{} {}", request.method, request.url),
            Call::Env(name) => format!("read the environment variable `{name}`"),
            Call::Clock => "read the real clock".to_string(),
            Call::Sleep(ms) => format!("wait {ms} ms"),
            Call::Tool { name, args } => {
                format!("call the tool `{name}` with {} bytes", args.len())
            }
        }
    }
}

/// What the world answered a call.
pub(crate) enum Answer<'a> {
    Path(&'a Result<PathBuf, String>),
    Text(&'a Result<String, String>),
    Done(&'a Result<(), String>),
    Names(&'a Result<Vec<String>, String>),
    Bool(bool),
    Response(&'a Result<HttpResponse, String>),
    Env(&'a Option<String>),
    Clock(i64),
    Slept,
    Tool(&'a Result<String, String>),
}

/// `{"ok": …}` or `{"err": "…"}`.
fn either<T>(result: &Result<T, String>, ok: impl FnOnce(&T) -> Value) -> Value {
    match result {
        Ok(value) => json!({ "ok": ok(value) }),
        Err(message) => json!({ "err": message }),
    }
}

impl Answer<'_> {
    /// The answer as an event's `result`, payloads by hash.
    pub(crate) fn to_json(&self, payloads: &mut dyn Payloads) -> Value {
        match self {
            Answer::Path(result) => either(result, |path| json!(path_text(path))),
            Answer::Text(result) => either(result, |text| json!(payloads.put(text, false))),
            Answer::Done(result) => either(result, |()| Value::Null),
            Answer::Names(result) => either(result, |names| json!(names)),
            Answer::Bool(there) => json!({ "ok": there }),
            Answer::Response(result) => either(result, |response| {
                let headers = serde_json::to_string(&response.headers).unwrap_or_default();
                json!({
                    "status": response.status,
                    "headers": payloads.put(&headers, false),
                    "body": payloads.put(&response.body, false),
                })
            }),
            Answer::Env(value) => {
                json!({ "ok": value.as_deref().map(|value| payloads.put(value, true)) })
            }
            Answer::Clock(now) => json!({ "ok": now }),
            Answer::Slept => json!({ "ok": null }),
            Answer::Tool(result) => either(result, |text| json!(payloads.put(text, false))),
        }
    }
}

// --- Reading answers back ----------------------------------------------------------

/// The `ok` value or the `err` message of a recorded result.
fn split(result: &Value) -> Option<Result<&Value, String>> {
    match (result.get("ok"), result.get("err")) {
        (Some(ok), None) => Some(Ok(ok)),
        (None, Some(Value::String(message))) => Some(Err(message.clone())),
        _ => None,
    }
}

/// A recorded result whose `ok` value is read by `ok`.
fn decode<T>(result: &Value, ok: impl FnOnce(&Value) -> Option<T>) -> Option<Result<T, String>> {
    match split(result)? {
        Ok(value) => ok(value).map(Ok),
        Err(message) => Some(Err(message)),
    }
}

fn blob_text(journal: &Journal, value: &Value) -> Option<String> {
    journal.text(value.as_str()?).map(str::to_string)
}

pub(crate) fn path(result: &Value, _journal: &Journal) -> Option<Result<PathBuf, String>> {
    decode(result, |ok| ok.as_str().map(PathBuf::from))
}

pub(crate) fn text(result: &Value, journal: &Journal) -> Option<Result<String, String>> {
    decode(result, |ok| blob_text(journal, ok))
}

pub(crate) fn done(result: &Value, _journal: &Journal) -> Option<Result<(), String>> {
    decode(result, |ok| ok.is_null().then_some(()))
}

pub(crate) fn names(result: &Value, _journal: &Journal) -> Option<Result<Vec<String>, String>> {
    decode(result, |ok| serde_json::from_value(ok.clone()).ok())
}

pub(crate) fn boolean(result: &Value, _journal: &Journal) -> Option<bool> {
    result.get("ok")?.as_bool()
}

pub(crate) fn response(result: &Value, journal: &Journal) -> Option<Result<HttpResponse, String>> {
    decode(result, |ok| {
        let headers = serde_json::from_str(&blob_text(journal, ok.get("headers")?)?).ok()?;
        Some(HttpResponse {
            status: u16::try_from(ok.get("status")?.as_u64()?).ok()?,
            headers,
            body: blob_text(journal, ok.get("body")?)?,
        })
    })
}

/// The outer `Option` is whether the record could be read; the inner one is the answer
/// itself, a variable that is set or not.
#[allow(clippy::option_option)]
pub(crate) fn env(result: &Value, journal: &Journal) -> Option<Option<String>> {
    match result.get("ok")? {
        Value::Null => Some(None),
        hash => blob_text(journal, hash).map(Some),
    }
}

pub(crate) fn clock(result: &Value, _journal: &Journal) -> Option<i64> {
    result.get("ok")?.as_i64()
}

pub(crate) fn tool(result: &Value, journal: &Journal) -> Option<Result<String, String>> {
    decode(result, |ok| blob_text(journal, ok))
}

pub(crate) fn slept(result: &Value, _journal: &Journal) -> Option<()> {
    result.get("ok")?.is_null().then_some(())
}

/// The blobs an event refers to.
pub(crate) fn event_blobs(event: &Event) -> Vec<String> {
    let mut found = Vec::new();
    let mut take = |value: Option<&Value>| {
        if let Some(Value::String(hash)) = value {
            found.push(hash.clone());
        }
    };
    let ok = event.result.get("ok");
    match event.op.as_str() {
        "fs.read" | "env" => take(ok),
        "tool" => {
            take(event.args.get("args"));
            take(ok);
        }
        "fs.write" => take(event.args.get("text")),
        "http" => {
            take(event.args.get("headers"));
            take(event.args.get("body"));
            take(ok.and_then(|ok| ok.get("headers")));
            take(ok.and_then(|ok| ok.get("body")));
        }
        _ => {}
    }
    found
}

// --- Describing events ---------------------------------------------------------------

/// A blob as `show` may print it: its size and hash, or only its size if it is secret.
fn blob_size(journal: &Journal, hash: &str) -> String {
    let bytes = journal.text(hash).map_or(0, str::len);
    if journal.is_secret(hash) {
        format!("{bytes} bytes (secret, not shown)")
    } else {
        format!("{bytes} bytes ({})", short(hash))
    }
}

/// A path as people write it: without the `\\?\` prefix Windows gives a resolved one.
/// Only for showing; the journal keeps the path exactly.
fn plain(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// An event in words: the interaction, and what the world answered. Secret payloads
/// are described by size alone.
#[must_use]
pub fn describe(event: &Event, journal: &Journal) -> String {
    let arg = |key: &str| plain(event.args.get(key).and_then(Value::as_str).unwrap_or("?"));
    let answer = match split(&event.result) {
        Some(Err(message)) => format!("failed: {message}"),
        Some(Ok(ok)) => match event.op.as_str() {
            "fs.resolve" => plain(ok.as_str().unwrap_or("?")).to_string(),
            "fs.read" | "tool" => blob_size(journal, ok.as_str().unwrap_or("")),
            "fs.list" => format!("{} names", ok.as_array().map_or(0, Vec::len)),
            "fs.exists" => if ok.as_bool() == Some(true) {
                "yes"
            } else {
                "no"
            }
            .to_string(),
            "http" => format!(
                "{}, body {}",
                ok.get("status").and_then(Value::as_u64).unwrap_or(0),
                blob_size(
                    journal,
                    ok.get("body").and_then(Value::as_str).unwrap_or("")
                )
            ),
            "env" => match ok.as_str() {
                Some(hash) => format!("a value ({})", blob_size(journal, hash)),
                None => "not set".to_string(),
            },
            "clock" => format!("{} ms", ok.as_i64().unwrap_or(0)),
            "sleep" => "waited".to_string(),
            _ => "done".to_string(),
        },
        None => "an answer this toolchain cannot read".to_string(),
    };
    let what = match event.op.as_str() {
        "fs.resolve" => format!("resolve `{}`", arg("path")),
        "fs.read" => format!("read {}", arg("real")),
        "fs.write" => format!(
            "write {} to {}",
            blob_size(journal, arg("text")),
            arg("real")
        ),
        "fs.list" => format!("list {}", arg("real")),
        "fs.exists" => format!("check whether {} exists", arg("real")),
        "http" => format!("{} {}", arg("method"), arg("url")),
        "env" => format!("read the environment variable `{}`", arg("name")),
        "clock" => "read the real clock".to_string(),
        "sleep" => format!(
            "wait {} ms",
            event.args.get("ms").and_then(Value::as_u64).unwrap_or(0)
        ),
        "tool" => format!(
            "call the tool `{}` with {}",
            arg("name"),
            blob_size(journal, arg("args"))
        ),
        other => other.to_string(),
    };
    format!("{what} → {answer}")
}

/// Provenance in words: the operation, what it named, and the authority it used.
#[must_use]
pub fn describe_provenance(provenance: &Provenance) -> String {
    let mut out = provenance.operation.clone();
    if !provenance.target.is_empty() {
        out.push_str(" `");
        out.push_str(&provenance.target);
        out.push('`');
    }
    if !provenance.authority.is_empty() {
        out.push_str(" under ");
        out.push_str(&provenance.authority.join(" → "));
    }
    if !provenance.principal.is_empty() {
        out.push_str(" as ");
        out.push_str(&provenance.principal);
    }
    out
}

/// An event as `journal show --json` prints it: each payload replaced by its size and
/// hash — or, if it is secret, by its size alone.
#[must_use]
pub fn shown(event: &Event, journal: &Journal) -> Value {
    let blob = |value: &Value| -> Value {
        let Some(hash) = value.as_str() else {
            return value.clone();
        };
        let bytes = journal.text(hash).map_or(0, str::len);
        if journal.is_secret(hash) {
            json!({ "secret": true, "bytes": bytes })
        } else {
            json!({ "blob": hash, "bytes": bytes })
        }
    };
    let mut args = event.args.clone();
    let mut result = event.result.clone();
    let replace = |value: &mut Value, key: &str| {
        if let Some(slot) = value.get_mut(key) {
            *slot = blob(slot);
        }
    };
    match event.op.as_str() {
        "fs.read" | "env" => replace(&mut result, "ok"),
        "fs.write" => replace(&mut args, "text"),
        "tool" => {
            replace(&mut args, "args");
            replace(&mut result, "ok");
        }
        "http" => {
            replace(&mut args, "headers");
            replace(&mut args, "body");
            if let Some(ok) = result.get_mut("ok") {
                replace(ok, "headers");
                replace(ok, "body");
            }
        }
        _ => {}
    }
    json!({
        "index": event.index,
        "at_us": event.at_us,
        "op": event.op,
        "provenance": event.provenance,
        "args": args,
        "result": result,
        "described": describe(event, journal),
    })
}

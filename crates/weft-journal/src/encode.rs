//! How host calls and the world's answers are written into events, and read back.
//!
//! Recording and replay build an event's arguments with the same code, so a replay
//! can compare the call it is asked to make with the recorded one exactly: the same
//! operation, on the same paths and URLs, with payloads of the same hashes.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use wyrd_eval::{
    dollars, Citation, Declassification, Evidence, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, Provenance,
};

use crate::chain::{blob_hash, short};
use crate::seal::{is_keyed, Key};
use crate::{Event, Journal};

/// One host call, with its arguments.
pub(crate) enum Call<'a> {
    Resolve(&'a str),
    Read(&'a Path),
    Write(&'a Path, &'a str),
    List(&'a Path),
    Exists(&'a Path),
    Http(&'a HttpRequest),
    Model(&'a ModelCall),
    Env(&'a str),
    Clock,
    Sleep(u64),
    Tool {
        name: &'a str,
        args: &'a str,
    },
    /// A file cited as evidence (M31.6): recorded by its kind, its path as written, and
    /// where it really was; what it held is the answer, by size and hash.
    Cite(&'a Citation),
    /// A declassification (M32): the labels taken off a value and those it was given,
    /// the reason stated, and the value itself, which is a payload.
    Declassify(&'a Declassification),
}

/// Where a call's payloads go: a recording stores them, a replay needs only their
/// names.
pub(crate) trait Payloads {
    /// Store `text` (or not) and return the name it is referred to by.
    fn put(&mut self, text: &str, secret: bool) -> String;

    /// Whether a listing's names are kept as a payload, by its name, where a plain
    /// journal writes them in the event: a ledger keeps no payload in an event, and a
    /// listing that carries a label is sealed like any other answer (M35).
    fn listed_by_name(&self) -> bool {
        false
    }
}

/// Payloads by name only, stored nowhere: the hash anyone can compute, or, under a key,
/// the keyed hash a sealed payload is referred to by (M35).
pub(crate) struct Named<'k>(pub(crate) Option<&'k Key>);

impl Payloads for Named<'_> {
    fn put(&mut self, text: &str, _secret: bool) -> String {
        match self.0 {
            Some(key) => key.name(text),
            None => blob_hash(text),
        }
    }

    fn listed_by_name(&self) -> bool {
        self.0.is_some()
    }
}

/// Which of an interaction's payloads are kept sealed where its file names a key (M35,
/// ADR-0044): what it sent, what it was answered, both, or neither. One table, which the
/// recorder writes by and a reader checks by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seals {
    /// What it sent carries a label.
    pub(crate) sent: bool,
    /// What it was answered carries a label.
    pub(crate) answered: bool,
}

impl Seals {
    /// What an interaction seals, from the labels its provenance says it sent and was
    /// answered with. A declassification's provenance carries none, and what it
    /// declassified carried a label if it took one off or left one on.
    fn of(provenance: &Provenance, declassified: bool) -> Self {
        Seals {
            sent: declassified || !provenance.labels_in.is_empty(),
            answered: !provenance.labels_out.is_empty(),
        }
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
            Call::Model(_) => "model",
            Call::Env(_) => "env",
            Call::Clock => "clock",
            Call::Sleep(_) => "sleep",
            Call::Tool { .. } => "tool",
            Call::Cite(_) => "cite",
            Call::Declassify(_) => "declassify",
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
            // The prompt and what frames it are payloads like a request's body: what
            // the model was asked is part of what the run did.
            Call::Model(call) => json!({
                "provider": call.provider,
                "model": call.model,
                "endpoint": call.endpoint,
                "system": call.system.as_deref().map(|system| payloads.put(system, false)),
                "prompt": payloads.put(&call.prompt, false),
                "max_tokens": call.max_tokens,
                "price": call.price.map(|price| json!([price.input, price.output])),
            }),
            Call::Env(name) => json!({ "name": name }),
            Call::Clock => json!({}),
            Call::Sleep(ms) => json!({ "ms": ms }),
            Call::Tool { name, args } => {
                json!({ "name": name, "args": payloads.put(args, false) })
            }
            // No payload: the file's bytes are never written down, only its hashes.
            Call::Cite(citation) => json!({
                "kind": citation.kind,
                "path": citation.path,
                "real": path_text(&citation.real),
            }),
            // The value is a payload, as what a write wrote is: a ledger keeps its
            // hash. The reason is the program's own statement, and is kept in the clear.
            Call::Declassify(act) => json!({
                "removed": act.removed,
                "to": act.to,
                "reason": act.reason,
                "value": payloads.put(&act.value, false),
            }),
        }
    }

    /// Which of the call's payloads its record keeps sealed, made for `provenance`.
    pub(crate) fn seals(&self, provenance: &Provenance) -> Seals {
        let declassified = match self {
            Call::Declassify(act) => !act.removed.is_empty() || !act.to.is_empty(),
            _ => false,
        };
        Seals::of(provenance, declassified)
    }

    /// The call in words, for a divergence. A payload it sent is told by the start of
    /// the name `names` gives it: its record's, so nothing is said of a sealed payload
    /// that its record does not say.
    pub(crate) fn describe(&self, names: &mut dyn Payloads) -> String {
        let shown = |real: &Path| plain(&path_text(real)).to_string();
        match self {
            Call::Resolve(path) => format!("resolve `{path}`"),
            Call::Read(real) => format!("read {}", shown(real)),
            Call::Write(real, text) => {
                format!("write {} bytes to {}", text.len(), shown(real))
            }
            Call::List(real) => format!("list {}", shown(real)),
            Call::Exists(real) => format!("check whether {} exists", shown(real)),
            // What a request sends is part of what it is: two posts to one URL are
            // told apart by their bodies.
            Call::Http(request) => match &request.body {
                Some(body) => format!(
                    "{} {} with {} bytes ({})",
                    request.method,
                    request.url,
                    body.len(),
                    short(&names.put(body, false))
                ),
                None => format!("{} {}", request.method, request.url),
            },
            Call::Model(call) => format!(
                "ask {}/{} with {} bytes, for at most {} tokens",
                call.provider,
                call.model,
                call.prompt.len(),
                call.max_tokens
            ),
            Call::Env(name) => format!("read the environment variable `{name}`"),
            Call::Clock => "read the real clock".to_string(),
            Call::Sleep(ms) => format!("wait {ms} ms"),
            Call::Tool { name, args } => {
                format!("call the tool `{name}` with {} bytes", args.len())
            }
            Call::Cite(citation) => {
                format!("cite {} as {}", citation.path, citation.kind)
            }
            Call::Declassify(act) => format!(
                "declassify {} bytes ({}), {}, because {:?}",
                act.value.len(),
                short(&names.put(&act.value, false)),
                taken(&act.removed, &act.to),
                act.reason
            ),
        }
    }
}

/// What a declassification did to a value's labels, in words: those it took off, and
/// those it left on.
fn taken(removed: &[String], to: &[String]) -> String {
    let set = |names: &[String]| format!("{{{}}}", names.join(", "));
    let off = if removed.is_empty() {
        "taking off nothing".to_string()
    } else {
        format!("taking off {}", set(removed))
    };
    if to.is_empty() {
        format!("{off}, leaving no label")
    } else {
        format!("{off}, leaving {}", set(to))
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
    /// A model's answer, and what it cost at the price the call carried, if it carried
    /// one.
    Model(&'a Result<ModelAnswer, String>, Option<u64>),
    Env(&'a Option<String>),
    Clock(i64),
    Slept,
    Tool(&'a Result<String, String>),
    /// What a cited file held: its size and hashes, which are not payloads.
    Evidence(&'a Result<Evidence, String>),
    /// A declassification is made by the run itself, and answers nothing.
    Declassified,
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
            // The names in the event, or kept as a payload: the list as compact JSON.
            Answer::Names(result) => either(result, |names| {
                if payloads.listed_by_name() {
                    json!(payloads.put(&json!(names).to_string(), false))
                } else {
                    json!(names)
                }
            }),
            Answer::Bool(there) => json!({ "ok": there }),
            Answer::Response(result) => either(result, |response| {
                let headers = serde_json::to_string(&response.headers).unwrap_or_default();
                json!({
                    "status": response.status,
                    "headers": payloads.put(&headers, false),
                    "body": payloads.put(&response.body, false),
                })
            }),
            Answer::Model(result, cost) => either(result, |answer| {
                json!({
                    "text": payloads.put(&answer.text, false),
                    "input_tokens": answer.input_tokens,
                    "output_tokens": answer.output_tokens,
                    "stop": answer.stop,
                    "cost_nanodollars": cost,
                })
            }),
            Answer::Env(value) => {
                json!({ "ok": value.as_deref().map(|value| payloads.put(value, true)) })
            }
            Answer::Clock(now) => json!({ "ok": now }),
            Answer::Slept | Answer::Declassified => json!({ "ok": null }),
            Answer::Tool(result) => either(result, |text| json!(payloads.put(text, false))),
            Answer::Evidence(result) => either(result, |evidence| {
                json!({
                    "size": evidence.size,
                    "blake3": evidence.blake3,
                    "sha256": evidence.sha256,
                })
            }),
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

pub(crate) fn names(result: &Value, journal: &Journal) -> Option<Result<Vec<String>, String>> {
    decode(result, |ok| match ok.as_str() {
        // Kept as a payload: a listing that carries a label, sealed (M35).
        Some(reference) => serde_json::from_str(journal.text(reference)?).ok(),
        None => serde_json::from_value(ok.clone()).ok(),
    })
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

pub(crate) fn model(result: &Value, journal: &Journal) -> Option<Result<ModelAnswer, String>> {
    decode(result, |ok| {
        Some(ModelAnswer {
            text: blob_text(journal, ok.get("text")?)?,
            input_tokens: ok.get("input_tokens")?.as_u64()?,
            output_tokens: ok.get("output_tokens")?.as_u64()?,
            stop: ok.get("stop")?.as_str()?.to_string(),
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

pub(crate) fn declassified(result: &Value, _journal: &Journal) -> Option<()> {
    result.get("ok")?.is_null().then_some(())
}

pub(crate) fn evidence(result: &Value, _journal: &Journal) -> Option<Result<Evidence, String>> {
    decode(result, evidence_of)
}

/// A citation's recorded answer, `{"size", "blake3", "sha256"}`, as evidence.
#[must_use]
pub fn evidence_of(ok: &Value) -> Option<Evidence> {
    Some(Evidence {
        size: ok.get("size")?.as_u64()?,
        blake3: ok.get("blake3")?.as_str()?.to_string(),
        sha256: ok.get("sha256")?.as_str()?.to_string(),
    })
}

/// The strings among `places`: each is a reference to a payload.
fn references(places: &[Option<&Value>]) -> Vec<String> {
    places
        .iter()
        .filter_map(|place| place.and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// The payloads the interaction `op` refers to among what it sent: its arguments. An
/// intent's are its event's.
pub(crate) fn sent_refs(op: &str, args: &Value) -> Vec<String> {
    match op {
        "tool" => references(&[args.get("args")]),
        "fs.write" => references(&[args.get("text")]),
        "declassify" => references(&[args.get("value")]),
        "http" => references(&[args.get("headers"), args.get("body")]),
        "model" => references(&[args.get("system"), args.get("prompt")]),
        _ => Vec::new(),
    }
}

/// The payloads the interaction `op` refers to among what it was answered. A listing's
/// names are one where they are a string: a ledger's, and a sealed listing's (M35).
pub(crate) fn answered_refs(op: &str, result: &Value) -> Vec<String> {
    let ok = result.get("ok");
    match op {
        "fs.read" | "env" | "tool" | "fs.list" => references(&[ok]),
        "http" => references(&[
            ok.and_then(|ok| ok.get("headers")),
            ok.and_then(|ok| ok.get("body")),
        ]),
        "model" => references(&[ok.and_then(|ok| ok.get("text"))]),
        _ => Vec::new(),
    }
}

/// The payloads an event refers to: what it sent, then what it was answered.
pub(crate) fn event_blobs(event: &Event) -> Vec<String> {
    let mut found = sent_refs(&event.op, &event.args);
    found.extend(answered_refs(&event.op, &event.result));
    found
}

/// Which of a recorded event's payloads its file keeps sealed, where it names a key:
/// what [`Call::seals`] said of the call it records.
pub(crate) fn event_seals(event: &Event) -> Seals {
    let labeled = |key: &str| {
        let listed = event.args.get(key).and_then(Value::as_array);
        listed.is_some_and(|labels| !labels.is_empty())
    };
    let declassified = event.op == "declassify" && (labeled("removed") || labeled("to"));
    Seals::of(&event.provenance, declassified)
}

/// Whether an event keeps in the clear a payload that a file with a key seals: one that
/// carries a label, referred to by a hash anyone can compute, or a listing's names
/// written in the event itself. In a ledger, where a secret payload is kept not at all,
/// the word that stands for it is not one.
pub(crate) fn in_the_clear(event: &Event, ledger: bool) -> bool {
    let seals = event_seals(event);
    let kept_out = |reference: &String| ledger && reference == crate::SECRET;
    let clear = |reference: &String| !(is_keyed(reference) || kept_out(reference));
    // A listing is the one answer a plain journal writes into its event, and a sealed
    // one keeps as a payload: its names in the event are its payload in the clear.
    let listed = event.op == "fs.list" && event.result.get("ok").is_some_and(Value::is_array);
    (seals.sent && sent_refs(&event.op, &event.args).iter().any(clear))
        || (seals.answered && (listed || answered_refs(&event.op, &event.result).iter().any(clear)))
}

/// The labels an event's sealed payloads carried: those it sent, with the ones a
/// declassification took off and left on, and those it was answered with.
pub(crate) fn sealed_labels(event: &Event) -> Vec<String> {
    let seals = event_seals(event);
    let mut labels = Vec::new();
    if seals.sent
        && sent_refs(&event.op, &event.args)
            .iter()
            .any(|r| is_keyed(r))
    {
        labels.extend(event.provenance.labels_in.iter().cloned());
        if event.op == "declassify" {
            for key in ["removed", "to"] {
                let listed = event.args.get(key).and_then(Value::as_array);
                let named = listed.into_iter().flatten().filter_map(Value::as_str);
                labels.extend(named.map(str::to_string));
            }
        }
    }
    if seals.answered
        && answered_refs(&event.op, &event.result)
            .iter()
            .any(|r| is_keyed(r))
    {
        labels.extend(event.provenance.labels_out.iter().cloned());
    }
    labels
}

// --- Describing events ---------------------------------------------------------------

/// A blob as `show` may print it: its size and hash, or only its size if it is secret.
/// A ledger kept neither its text nor, for a secret one, its hash (M28). A sealed
/// payload is told by its size and the start of its keyed name, with or without its key
/// (M35): its size is what sealing does not hide.
fn blob_size(journal: &Journal, hash: &str) -> String {
    if journal.header.ledger {
        return if hash == crate::SECRET {
            "a secret, not kept".to_string()
        } else if is_keyed(hash) {
            format!("by keyed hash {}", short(hash))
        } else {
            format!("by hash {}", short(hash))
        };
    }
    let bytes = journal.size(hash).unwrap_or(0);
    if journal.is_secret(hash) {
        format!("{bytes} bytes (secret, not shown)")
    } else if is_keyed(hash) {
        format!("{bytes} bytes (sealed, {})", short(hash))
    } else {
        format!("{bytes} bytes ({})", short(hash))
    }
}

/// A path as people write it: without the `\\?\` prefix Windows gives a resolved one.
/// Only for showing; the journal keeps the path exactly.
fn plain(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// Whether an interaction is an act — one that changes the world — rather than an
/// observation of it: a file written, or a request that is not a GET. A preview records
/// an act without performing it, and an execution performs only the acts recorded.
#[must_use]
pub fn is_act(event: &Event) -> bool {
    act(&event.op, &event.args)
}

/// Whether the interaction `op`, made with `args`, is an act.
pub(crate) fn act(op: &str, args: &Value) -> bool {
    match op {
        "fs.write" => true,
        "http" => args.get("method").and_then(Value::as_str) != Some("GET"),
        _ => false,
    }
}

/// An event in words: the interaction, and what the world answered. Secret payloads
/// are described by size alone. In a preview, an act reads as what would be done.
#[must_use]
pub fn describe(event: &Event, journal: &Journal) -> String {
    let made = described(event, journal);
    if !event.previewed {
        return made;
    }
    let (what, answer) = made.split_once(" → ").unwrap_or((&made, ""));
    // An act, or a wait: neither was made.
    if is_act(event) || event.op == "sleep" {
        format!("would {what}")
    } else {
        // An observation of something the preview itself "did".
        format!("{what} → {answer}, as previewed")
    }
}

/// What a cited file held, in words: its size and the start of each hash.
fn held(ok: &Value) -> String {
    match evidence_of(ok) {
        Some(evidence) => format!(
            "{} bytes, blake3 {}, sha256 {}",
            evidence.size,
            short(&evidence.blake3),
            short(&evidence.sha256)
        ),
        None => "an answer this toolchain cannot read".to_string(),
    }
}

/// A recorded declassification in words (M32): what was declassified, by its size and
/// hash, the labels taken off and left on, and the reason given.
fn declassification(event: &Event, journal: &Journal) -> String {
    let text = |key: &str| event.args.get(key).and_then(Value::as_str).unwrap_or("?");
    let labels = |key: &str| -> Vec<String> {
        let listed = event.args.get(key).and_then(Value::as_array);
        listed
            .into_iter()
            .flatten()
            .filter_map(|label| label.as_str().map(str::to_string))
            .collect()
    };
    format!(
        "declassify {}, {}, because {:?}",
        blob_size(journal, text("value")),
        taken(&labels("removed"), &labels("to")),
        text("reason")
    )
}

/// An event in words, as an interaction that was made.
fn described(event: &Event, journal: &Journal) -> String {
    let arg = |key: &str| plain(event.args.get(key).and_then(Value::as_str).unwrap_or("?"));
    let answer = match split(&event.result) {
        Some(Err(message)) => format!("failed: {message}"),
        Some(Ok(ok)) => match event.op.as_str() {
            "fs.resolve" => plain(ok.as_str().unwrap_or("?")).to_string(),
            "fs.read" | "tool" => blob_size(journal, ok.as_str().unwrap_or("")),
            "fs.list" => match ok.as_str() {
                // A ledger keeps a listing's names by their hash.
                Some(hash) if journal.header.ledger => {
                    format!("names {}", blob_size(journal, hash))
                }
                // A journal keeps a listing that carries a label as a sealed payload.
                Some(hash) => format!("names in {}", blob_size(journal, hash)),
                None => format!("{} names", ok.as_array().map_or(0, Vec::len)),
            },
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
            "model" => {
                let count = |key: &str| ok.get(key).and_then(Value::as_u64).unwrap_or(0);
                let cost = ok
                    .get("cost_nanodollars")
                    .and_then(Value::as_u64)
                    .map_or_else(String::new, |cost| format!(", {}", dollars(cost)));
                let stop = match ok.get("stop").and_then(Value::as_str) {
                    Some("end") | None => String::new(),
                    Some(other) => format!(", stopped at `{other}`"),
                };
                format!(
                    "{}, {} input and {} output tokens{cost}{stop}",
                    blob_size(
                        journal,
                        ok.get("text").and_then(Value::as_str).unwrap_or("")
                    ),
                    count("input_tokens"),
                    count("output_tokens"),
                )
            }
            "env" => match ok.as_str() {
                Some(hash) => format!("a value ({})", blob_size(journal, hash)),
                None => "not set".to_string(),
            },
            "clock" => format!("{} ms", ok.as_i64().unwrap_or(0)),
            "sleep" => "waited".to_string(),
            "cite" => held(ok),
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
        "http" => match event.args.get("body").and_then(Value::as_str) {
            Some(body) => format!(
                "{} {} with {}",
                arg("method"),
                arg("url"),
                blob_size(journal, body)
            ),
            None => format!("{} {}", arg("method"), arg("url")),
        },
        "model" => format!(
            "ask {}/{} with {}",
            arg("provider"),
            arg("model"),
            blob_size(journal, arg("prompt"))
        ),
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
        "cite" => format!("cite {} as {}", arg("path"), arg("kind")),
        "declassify" => declassification(event, journal),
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
    if !provenance.actor.is_empty() {
        out.push_str(" in actor `");
        out.push_str(&provenance.actor);
        out.push('`');
    }
    // The labels it sent out of the run, and those its answer was given (M31).
    if !provenance.labels_in.is_empty() {
        let _ = write!(out, ", sending {{{}}}", provenance.labels_in.join(", "));
    }
    if !provenance.labels_out.is_empty() {
        let _ = write!(
            out,
            ", answered with {{{}}}",
            provenance.labels_out.join(", ")
        );
    }
    out
}

/// An event as `journal show --json` prints it: each payload replaced by its size and
/// hash — or, if it is secret, by its size alone. A sealed payload is its size and its
/// keyed name (M35), and in a ledger its keyed name alone.
#[must_use]
pub fn shown(event: &Event, journal: &Journal) -> Value {
    let blob = |value: &Value| -> Value {
        let Some(hash) = value.as_str() else {
            return value.clone();
        };
        if journal.header.ledger {
            return if hash == crate::SECRET {
                json!({ "secret": true })
            } else if is_keyed(hash) {
                json!({ "keyed": hash })
            } else {
                json!({ "hash": hash })
            };
        }
        let bytes = journal.size(hash).unwrap_or(0);
        if journal.is_secret(hash) {
            json!({ "secret": true, "bytes": bytes })
        } else if is_keyed(hash) {
            json!({ "sealed": hash, "bytes": bytes })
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
    // A listing kept sealed is a payload like any other. The list itself, and the plain
    // hash a ledger keeps of it, are shown as they always were.
    let sealed_listing =
        event.op == "fs.list" && (result.get("ok").and_then(Value::as_str)).is_some_and(is_keyed);
    match event.op.as_str() {
        "fs.read" | "env" => replace(&mut result, "ok"),
        "fs.list" if sealed_listing => replace(&mut result, "ok"),
        "fs.write" => replace(&mut args, "text"),
        "declassify" => replace(&mut args, "value"),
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
        "model" => {
            replace(&mut args, "system");
            replace(&mut args, "prompt");
            if let Some(ok) = result.get_mut("ok") {
                replace(ok, "text");
            }
        }
        _ => {}
    }
    let mut shown = json!({
        "index": event.index,
        "at_us": event.at_us,
        "op": event.op,
        "provenance": event.provenance,
        "args": args,
        "result": result,
        "described": describe(event, journal),
    });
    // In a preview: an interaction that was not made, with the answer it was assumed
    // to have.
    if event.previewed {
        shown["previewed"] = json!(true);
    }
    shown
}

#[cfg(test)]
mod tests {
    //! The encoding held to the format's specification (`docs/spec/journal.md`, M31.8):
    //! every kind of call is an operation its `ops` table names, with the arguments it
    //! names, and an event's blob references are where its `references` table puts them.

    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use serde_json::{json, Value};
    use wyrd_eval::{
        Citation, Declassification, Evidence, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    };

    use super::{
        answered_refs, event_blobs, event_seals, in_the_clear, sealed_labels, sent_refs, Answer,
        Call, Named, Seals,
    };
    use crate::{Event, Key};

    /// The specification, built into the test: this crate reaches no file, even in a test
    /// (`wyrd-eval/tests/authority_safety.rs` holds it to that).
    const SPEC: &str = include_str!("../../../docs/spec/journal.md");

    /// The specification's table `name`, row by row, as cells.
    fn table(name: &str) -> Vec<Vec<String>> {
        let marker = format!("<!-- table: {name} -->");
        let rows: Vec<Vec<String>> = SPEC
            .lines()
            .skip_while(|line| line.trim() != marker)
            .skip(1)
            .take_while(|line| line.starts_with('|'))
            .map(|line| {
                line.trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|cell| cell.trim().to_string())
                    .collect()
            })
            .collect();
        rows[2..].to_vec()
    }

    /// The names in backticks in a cell.
    fn ticked(cell: &str) -> Vec<String> {
        cell.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }

    fn leak<T>(value: T) -> &'static T {
        Box::leak(Box::new(value))
    }

    /// One call of every kind, each with the answer the world gives it.
    fn every_call() -> Vec<(Call<'static>, Answer<'static>)> {
        let real = Path::new("/work/data/a.txt");
        let request = leak(HttpRequest {
            method: "POST",
            url: "https://api.example.com/v1".to_string(),
            headers: vec![("accept".to_string(), "text/plain".to_string())],
            body: Some("sent".to_string()),
        });
        let model = leak(ModelCall {
            provider: "anthropic".to_string(),
            model: "claude-opus-5-5".to_string(),
            endpoint: "https://api.anthropic.com/v1/messages".to_string(),
            system: Some("system".to_string()),
            prompt: "prompt".to_string(),
            max_tokens: 1,
            price: None,
        });
        let citation = leak(Citation {
            path: "a.txt".to_string(),
            real: real.to_path_buf(),
            kind: "a.kind".to_string(),
        });
        let act = leak(Declassification {
            removed: vec!["pii".to_string()],
            to: vec!["internal".to_string()],
            reason: "a reason".to_string(),
            value: "{}".to_string(),
        });
        let calls = vec![
            (
                Call::Resolve("data"),
                Answer::Path(leak(Ok(real.to_path_buf()))),
            ),
            (Call::Read(real), Answer::Text(leak(Ok("read".to_string())))),
            (Call::Write(real, "written"), Answer::Done(leak(Ok(())))),
            (
                Call::List(real),
                Answer::Names(leak(Ok(vec!["a".to_string()]))),
            ),
            (Call::Exists(real), Answer::Bool(true)),
            (
                Call::Http(request),
                Answer::Response(leak(Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: "answered".to_string(),
                }))),
            ),
            (
                Call::Model(model),
                Answer::Model(
                    leak(Ok(ModelAnswer {
                        text: "answer".to_string(),
                        input_tokens: 1,
                        output_tokens: 1,
                        stop: "end".to_string(),
                    })),
                    Some(1),
                ),
            ),
            (
                Call::Env("NAME"),
                Answer::Env(leak(Some("value".to_string()))),
            ),
            (Call::Clock, Answer::Clock(1)),
            (Call::Sleep(1), Answer::Slept),
            (
                Call::Tool {
                    name: "tool",
                    args: "given",
                },
                Answer::Tool(leak(Ok("taken".to_string()))),
            ),
            (
                Call::Cite(citation),
                Answer::Evidence(leak(Ok(Evidence {
                    size: 1,
                    blake3: "b".to_string(),
                    sha256: "s".to_string(),
                }))),
            ),
            (Call::Declassify(act), Answer::Declassified),
        ];
        for (call, _) in &calls {
            // No `_` arm: a new kind of call stops this compiling until it is made above.
            match call {
                Call::Resolve(_)
                | Call::Read(_)
                | Call::Write(..)
                | Call::List(_)
                | Call::Exists(_)
                | Call::Http(_)
                | Call::Model(_)
                | Call::Env(_)
                | Call::Clock
                | Call::Sleep(_)
                | Call::Tool { .. }
                | Call::Cite(_)
                | Call::Declassify(_) => {}
            }
        }
        calls
    }

    #[test]
    fn every_call_is_an_operation_the_specification_names_with_its_arguments() {
        let named: BTreeMap<String, BTreeSet<String>> = table("ops")
            .iter()
            .map(|row| {
                let args = ticked(&row[1]).into_iter().collect();
                (ticked(&row[0])[0].clone(), args)
            })
            .collect();
        let mut made = BTreeSet::new();
        for (call, _) in every_call() {
            let op = call.op();
            let Some(args) = named.get(op) else {
                panic!("the specification names no operation `{op}`");
            };
            let given: BTreeSet<String> = match call.args(&mut Named(None)) {
                Value::Object(map) => map.keys().cloned().collect(),
                other => panic!("`{op}`'s arguments are not an object: {other}"),
            };
            assert_eq!(&given, args, "`{op}`'s arguments");
            made.insert(op.to_string());
        }
        let named: BTreeSet<String> = named.keys().cloned().collect();
        assert_eq!(
            made, named,
            "the operations calls make, and those the table names"
        );
    }

    #[test]
    fn an_event_refers_to_blobs_where_the_specification_says() {
        let places: BTreeMap<String, Vec<String>> = table("references")
            .iter()
            .map(|row| (ticked(&row[0])[0].clone(), ticked(&row[1])))
            .collect();
        for (call, answer) in every_call() {
            let event = Event {
                index: 0,
                at_us: 0,
                op: call.op().to_string(),
                provenance: wyrd_eval::Provenance::default(),
                args: call.args(&mut Named(None)),
                result: answer.to_json(&mut Named(None)),
                previewed: false,
            };
            let ok = event.result.get("ok").cloned().unwrap_or(json!(null));
            let mut wanted: Vec<String> = places
                .get(&event.op)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|place| {
                    let (root, name) = place.split_once('.').unwrap_or((place, ""));
                    let at = if root == "args" { &event.args } else { &ok };
                    let at = if name.is_empty() { at } else { at.get(name)? };
                    at.as_str().map(str::to_string)
                })
                .collect();
            let mut found = event_blobs(&event);
            wanted.sort();
            found.sort();
            assert_eq!(found, wanted, "`{}`'s references", event.op);
        }
    }

    /// An event of `call` and `answer`, made for `provenance`, its payloads named as a
    /// file under `key` names the ones it seals.
    fn sealed_event(
        call: &Call,
        answer: &Answer,
        provenance: &wyrd_eval::Provenance,
        key: &Key,
    ) -> Event {
        let seals = call.seals(provenance);
        let named = |sealed: bool| Named(sealed.then_some(key));
        Event {
            index: 0,
            at_us: 0,
            op: call.op().to_string(),
            provenance: provenance.clone(),
            args: call.args(&mut named(seals.sent)),
            result: answer.to_json(&mut named(seals.answered)),
            previewed: false,
        }
    }

    #[test]
    fn a_recorded_event_seals_what_its_call_did_and_a_reader_sees_it() {
        let key = Key::from_bytes([7; 32]);
        let labeled = |sent: bool, answered: bool| wyrd_eval::Provenance {
            labels_in: if sent {
                vec!["pii".to_string()]
            } else {
                Vec::new()
            },
            labels_out: if answered {
                vec!["private".to_string()]
            } else {
                Vec::new()
            },
            ..wyrd_eval::Provenance::default()
        };
        for (sent, answered) in [(false, false), (true, false), (false, true), (true, true)] {
            let provenance = labeled(sent, answered);
            for (call, answer) in every_call() {
                let event = sealed_event(&call, &answer, &provenance, &key);
                let seals = call.seals(&provenance);
                // The recorder and a reader work from one table.
                assert_eq!(event_seals(&event), seals, "`{}`", event.op);
                // A declassification that took a label off seals what it declassified
                // whatever its provenance says, and nothing else differs from the labels.
                let declassified = event.op == "declassify";
                assert_eq!(seals.sent, sent || declassified, "`{}`", event.op);
                assert_eq!(seals.answered, answered, "`{}`", event.op);
                // Every reference on a sealed side is keyed, and none on a plain side.
                let keyed = |refs: &[String]| refs.iter().all(|r| super::is_keyed(r));
                let plain = |refs: &[String]| refs.iter().all(|r| !super::is_keyed(r));
                let sent_refs = sent_refs(&event.op, &event.args);
                let answered_refs = answered_refs(&event.op, &event.result);
                assert!(
                    if seals.sent {
                        keyed(&sent_refs)
                    } else {
                        plain(&sent_refs)
                    },
                    "`{}` sent {sent_refs:?}",
                    event.op
                );
                assert!(
                    if seals.answered {
                        keyed(&answered_refs)
                    } else {
                        plain(&answered_refs)
                    },
                    "`{}` was answered {answered_refs:?}",
                    event.op
                );
                // So nothing that carries a label is in the clear, in a journal or a ledger.
                assert!(!in_the_clear(&event, false), "`{}`", event.op);
                assert!(!in_the_clear(&event, true), "`{}`", event.op);
                // A listing that carries a label is a payload, and one that does not is
                // the list itself.
                if event.op == "fs.list" {
                    let ok = event.result.get("ok").expect("a listing answers");
                    assert_eq!(ok.is_string(), answered, "{ok}");
                }
            }
        }
    }

    #[test]
    fn an_event_seals_its_payloads_where_the_specification_says() {
        let key = Key::from_bytes([7; 32]);
        let references: BTreeMap<String, BTreeSet<String>> = table("references")
            .iter()
            .map(|row| {
                let places = ticked(&row[1]).into_iter().collect();
                (ticked(&row[0])[0].clone(), places)
            })
            .collect();
        let seals: BTreeMap<String, (Vec<String>, Vec<String>)> = table("seals")
            .iter()
            .map(|row| {
                let sides = (ticked(&row[1]), ticked(&row[2]));
                (ticked(&row[0])[0].clone(), sides)
            })
            .collect();
        // Every reference is sealed with what was sent or with what was answered.
        for (op, (sent, answered)) in &seals {
            let both: BTreeSet<String> = sent.iter().chain(answered).cloned().collect();
            assert_eq!(Some(&both), references.get(op), "`{op}`");
        }
        assert_eq!(seals.len(), references.len());
        // The name at a place of an event, where a string is there.
        let at = |event: &Event, place: &str| -> Option<String> {
            let (root, name) = place.split_once('.').unwrap_or((place, ""));
            let from = if root == "args" {
                event.args.clone()
            } else {
                event.result.get("ok").cloned().unwrap_or(json!(null))
            };
            if name.is_empty() {
                from.as_str().map(str::to_string)
            } else {
                from.get(name).and_then(Value::as_str).map(str::to_string)
            }
        };
        for (sends, answers) in [(true, false), (false, true)] {
            let label = |on: bool, name: &str| {
                if on {
                    vec![name.to_string()]
                } else {
                    Vec::new()
                }
            };
            let provenance = wyrd_eval::Provenance {
                labels_in: label(sends, "pii"),
                labels_out: label(answers, "private"),
                ..wyrd_eval::Provenance::default()
            };
            for (call, answer) in every_call() {
                let event = sealed_event(&call, &answer, &provenance, &key);
                let (sent, answered) = seals.get(&event.op).cloned().unwrap_or_default();
                // A declassification that took a label off sent one, whatever its
                // provenance says.
                let sends = sends || event.op == "declassify";
                for place in &sent {
                    if let Some(name) = at(&event, place) {
                        assert_eq!(super::is_keyed(&name), sends, "`{}` {place}", event.op);
                    }
                }
                for place in &answered {
                    if let Some(name) = at(&event, place) {
                        assert_eq!(super::is_keyed(&name), answers, "`{}` {place}", event.op);
                    }
                }
            }
        }
    }

    #[test]
    fn a_labeled_payload_by_a_plain_hash_is_in_the_clear() {
        let provenance = wyrd_eval::Provenance {
            labels_in: vec!["pii".to_string()],
            labels_out: vec!["private".to_string()],
            ..wyrd_eval::Provenance::default()
        };
        for (call, answer) in every_call() {
            // As a record made before payloads were sealed holds it: every name plain.
            let event = Event {
                index: 0,
                at_us: 0,
                op: call.op().to_string(),
                provenance: provenance.clone(),
                args: call.args(&mut Named(None)),
                result: answer.to_json(&mut Named(None)),
                previewed: false,
            };
            // A listing's names are in the event itself, which is as much in the clear.
            let refers = !event_blobs(&event).is_empty() || event.op == "fs.list";
            assert_eq!(in_the_clear(&event, false), refers, "`{}`", event.op);
            // The labels of what an event seals are those of its keyed payloads only.
            assert!(sealed_labels(&event).is_empty(), "`{}`", event.op);
        }
        // In a ledger, the word that stands for a secret payload is not a payload in the
        // clear: an environment variable's value is kept not at all.
        let env = Event {
            index: 0,
            at_us: 0,
            op: "env".to_string(),
            provenance: provenance.clone(),
            args: json!({ "name": "TOKEN" }),
            result: json!({ "ok": crate::SECRET }),
            previewed: false,
        };
        assert!(!in_the_clear(&env, true));
        assert!(in_the_clear(&env, false));
    }

    #[test]
    fn the_labels_of_what_an_event_seals_are_those_it_sent_and_was_answered_with() {
        let key = Key::from_bytes([7; 32]);
        let provenance = wyrd_eval::Provenance {
            labels_in: vec!["pii".to_string()],
            labels_out: vec!["private".to_string()],
            ..wyrd_eval::Provenance::default()
        };
        for (call, answer) in every_call() {
            let event = sealed_event(&call, &answer, &provenance, &key);
            let labels: BTreeSet<String> = sealed_labels(&event).into_iter().collect();
            let has = |refs: Vec<String>| !refs.is_empty();
            let mut wanted = BTreeSet::new();
            if has(sent_refs(&event.op, &event.args)) {
                wanted.insert("pii".to_string());
                if event.op == "declassify" {
                    // What it took off, and what it left on.
                    wanted.insert("internal".to_string());
                }
            }
            if has(answered_refs(&event.op, &event.result)) {
                wanted.insert("private".to_string());
            }
            assert_eq!(labels, wanted, "`{}`", event.op);
        }
        // With no labels, nothing is sealed but what a declassification took a label off.
        let plain = wyrd_eval::Provenance::default();
        for (call, _) in every_call() {
            let declassified = call.op() == "declassify";
            assert_eq!(
                call.seals(&plain),
                Seals {
                    sent: declassified,
                    answered: false
                },
                "`{}`",
                call.op()
            );
        }
    }
}

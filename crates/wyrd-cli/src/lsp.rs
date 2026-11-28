//! `wyrd lsp`: the Language Server Protocol (3.17) over standard input and output
//! (M28.7, ADR-0031). An editor shows what `wyrd check` says as the code is written, and
//! offers each diagnostic's repair as a quick fix: the repair law (§6.3), one click away.
//! It formats with `wyrd fmt`'s canonical form, comments kept, and outlines a module's
//! definitions.
//!
//! The protocol is the interface, so this subcommand has no `--json` face of its own:
//! every message it reads and writes is JSON already, framed as LSP frames it.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use serde_json::{json, Value};
use wyrd_syntax::ast::Item;
use wyrd_syntax::{format_source, parse, Diagnostic, Severity, Span};

/// LSP's error codes, as the specification numbers them.
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_REQUEST: i64 = -32600;
const SERVER_NOT_INITIALIZED: i64 = -32002;

/// Serve one editor until it says to stop: read each message from `input`, answer it on
/// `output`. Gives the exit code LSP asks for: 0 after `shutdown` then `exit`, 1 when
/// the editor went away without asking.
///
/// # Errors
///
/// Returns the error from reading or writing the streams.
pub fn serve(input: &mut impl BufRead, output: &mut impl Write) -> io::Result<i32> {
    let mut server = Server::default();
    while let Some(message) = read_message(input)? {
        let (replies, stop) = server.handle(&message);
        for reply in replies {
            write_message(output, &reply)?;
        }
        if let Some(code) = stop {
            return Ok(code);
        }
    }
    Ok(1)
}

/// One message from the editor, or `None` at the end of the input. A frame is a
/// `Content-Length` header, a blank line, and that many bytes of JSON.
fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length.unwrap_or(0)];
    input.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn write_message(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()
}

/// A document the editor has open: its text, its version, and what checking it found.
struct Document {
    text: String,
    version: Option<i64>,
    diagnostics: Vec<Diagnostic>,
}

impl Document {
    fn new(text: String, version: Option<i64>) -> Self {
        let diagnostics = crate::diagnostics_of(&text);
        Document {
            text,
            version,
            diagnostics,
        }
    }
}

#[derive(Default)]
struct Server {
    documents: HashMap<String, Document>,
    initialized: bool,
    shut_down: bool,
}

impl Server {
    /// Answer one message: what to send back, in order, and the exit code if the
    /// editor said to stop.
    fn handle(&mut self, message: &Value) -> (Vec<Value>, Option<i32>) {
        let method = message["method"].as_str().unwrap_or_default();
        let id = message.get("id").cloned();
        let params = &message["params"];
        if method == "exit" {
            return (Vec::new(), Some(i32::from(!self.shut_down)));
        }
        // A request (it has an id) is refused before `initialize` and after `shutdown`.
        if let Some(id) = &id {
            if !self.initialized && method != "initialize" {
                return (
                    vec![error(id, SERVER_NOT_INITIALIZED, "not initialized")],
                    None,
                );
            }
            if self.shut_down {
                return (
                    vec![error(id, INVALID_REQUEST, "the server is shut down")],
                    None,
                );
            }
        }
        let uri = params["textDocument"]["uri"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        match (method, id) {
            ("initialize", Some(id)) => {
                self.initialized = true;
                (vec![result(&id, &capabilities())], None)
            }
            ("shutdown", Some(id)) => {
                self.shut_down = true;
                (vec![result(&id, &Value::Null)], None)
            }
            ("textDocument/didOpen", None) => {
                let text = params["textDocument"]["text"].as_str().unwrap_or_default();
                let version = params["textDocument"]["version"].as_i64();
                let document = Document::new(text.to_string(), version);
                let published = publish(&uri, &document);
                self.documents.insert(uri, document);
                (vec![published], None)
            }
            ("textDocument/didChange", None) => {
                // The whole text, every time: the server asks for full synchronization.
                let Some(text) = params["contentChanges"]
                    .as_array()
                    .and_then(|changes| changes.last())
                    .and_then(|change| change["text"].as_str())
                else {
                    return (Vec::new(), None);
                };
                let version = params["textDocument"]["version"].as_i64();
                let document = Document::new(text.to_string(), version);
                let published = publish(&uri, &document);
                self.documents.insert(uri, document);
                (vec![published], None)
            }
            ("textDocument/didClose", None) => {
                self.documents.remove(&uri);
                let cleared = notification(
                    "textDocument/publishDiagnostics",
                    &json!({ "uri": uri, "diagnostics": [] }),
                );
                (vec![cleared], None)
            }
            ("textDocument/formatting", Some(id)) => {
                let edits = self
                    .documents
                    .get(&uri)
                    .map_or_else(|| json!([]), |document| formatting(&document.text));
                (vec![result(&id, &edits)], None)
            }
            ("textDocument/codeAction", Some(id)) => {
                let actions = self.documents.get(&uri).map_or_else(
                    || json!([]),
                    |document| code_actions(&uri, document, &params["range"]),
                );
                (vec![result(&id, &actions)], None)
            }
            ("textDocument/documentSymbol", Some(id)) => {
                let symbols = self
                    .documents
                    .get(&uri)
                    .map_or_else(|| json!([]), |document| symbols(&document.text));
                (vec![result(&id, &symbols)], None)
            }
            (_, Some(id)) => (
                vec![error(
                    &id,
                    METHOD_NOT_FOUND,
                    &format!("`{method}` is not served"),
                )],
                None,
            ),
            // Any other notification (`initialized`, `didSave`, `$/cancelRequest`, …)
            // needs nothing back.
            (_, None) => (Vec::new(), None),
        }
    }
}

/// What the server can do, told to the editor on `initialize`.
fn capabilities() -> Value {
    json!({
        "capabilities": {
            "positionEncoding": "utf-16",
            "textDocumentSync": { "openClose": true, "change": 1 },
            "documentFormattingProvider": true,
            "codeActionProvider": { "codeActionKinds": ["quickfix"] },
            "documentSymbolProvider": true,
        },
        "serverInfo": { "name": "wyrd", "version": crate::VERSION },
    })
}

fn result(id: &Value, result: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn notification(method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

/// What checking a document found, as the editor shows it.
fn publish(uri: &str, document: &Document) -> Value {
    let diagnostics: Vec<Value> = document
        .diagnostics
        .iter()
        .map(|diagnostic| lsp_diagnostic(diagnostic, &document.text))
        .collect();
    notification(
        "textDocument/publishDiagnostics",
        &json!({ "uri": uri, "version": document.version, "diagnostics": diagnostics }),
    )
}

/// A diagnostic as LSP has it. The repair is named on a second line of the message, so
/// an editor that offers no quick fix still says what would fix it.
fn lsp_diagnostic(diagnostic: &Diagnostic, text: &str) -> Value {
    let message = match &diagnostic.repair {
        Some(repair) => format!("{}\nrepair: {}", diagnostic.message, repair.description),
        None => diagnostic.message.clone(),
    };
    json!({
        "range": range(text, diagnostic.span),
        "severity": match diagnostic.severity {
            Severity::Error => 1,
            Severity::Warning => 2,
        },
        "code": diagnostic.code,
        "source": "wyrd",
        "message": message,
    })
}

/// A diagnostic's repair, as a quick fix for each one that touches the range `asked`.
fn code_actions(uri: &str, document: &Document, asked: &Value) -> Value {
    let wanted = (point(&asked["start"]), point(&asked["end"]));
    let actions: Vec<Value> = document
        .diagnostics
        .iter()
        .filter_map(|diagnostic| {
            let repair = diagnostic.repair.as_ref()?;
            let at = range_points(&document.text, diagnostic.span);
            // Ranges that touch, the ends included: a cursor on a diagnostic's edge
            // still gets its fix.
            (at.0 <= wanted.1 && wanted.0 <= at.1).then(|| {
                json!({
                    "title": repair.description,
                    "kind": "quickfix",
                    "isPreferred": true,
                    "diagnostics": [lsp_diagnostic(diagnostic, &document.text)],
                    "edit": { "changes": { uri: [{
                        "range": range(&document.text, repair.span),
                        "newText": repair.replacement,
                    }] } },
                })
            })
        })
        .collect();
    Value::Array(actions)
}

/// The whole document in canonical form, comments kept, as one edit; none when it is
/// canonical already, or does not parse.
fn formatting(text: &str) -> Value {
    let parsed = parse(text);
    if parsed.has_errors() {
        return json!([]);
    }
    let formatted = format_source(&parsed.module, text);
    if formatted == text {
        return json!([]);
    }
    let whole = Span::new(0, text.len());
    json!([{ "range": range(text, whole), "newText": formatted }])
}

/// The module's definitions, for an editor's outline.
fn symbols(text: &str) -> Value {
    let parsed = parse(text);
    let symbols: Vec<Value> = parsed
        .module
        .items
        .iter()
        .filter_map(|item| {
            let (name, kind) = match item {
                Item::Use { .. } => return None,
                Item::Fn { sig, .. } => (&sig.name, 12),
                Item::Struct { name, .. } => (name, 23),
                Item::Enum { name, .. } => (name, 10),
                Item::Trait { name, .. } | Item::Capability { name, .. } => (name, 11),
            };
            Some(json!({
                "name": name.text,
                "kind": kind,
                "detail": item.kind(),
                "range": range(text, item.span()),
                "selectionRange": range(text, name.span),
            }))
        })
        .collect();
    Value::Array(symbols)
}

fn range(text: &str, span: Span) -> Value {
    let (start, end) = range_points(text, span);
    json!({
        "start": { "line": start.0, "character": start.1 },
        "end": { "line": end.0, "character": end.1 },
    })
}

fn range_points(text: &str, span: Span) -> ((usize, usize), (usize, usize)) {
    (position(text, span.start), position(text, span.end))
}

/// Where byte `offset` of `text` is, as LSP counts it: a line from 0, and a column in
/// UTF-16 code units, which is what an editor counts unless it says otherwise.
fn position(text: &str, offset: u32) -> (usize, usize) {
    let mut at = (offset as usize).min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[line_start..].chars().map(char::len_utf16).sum();
    (line, column)
}

/// A position the editor sent: its line and column.
fn point(position: &Value) -> (usize, usize) {
    let field = |name: &str| {
        position[name]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0)
    };
    (field("line"), field("character"))
}

#[cfg(test)]
mod tests {
    use super::position;

    #[test]
    fn a_position_counts_lines_from_zero_and_columns_in_utf_16() {
        let text = "ab\nx😀y = 1\n";
        assert_eq!(position(text, 0), (0, 0));
        assert_eq!(position(text, 3), (1, 0));
        // `😀` is four bytes and two UTF-16 code units: `y` is at byte 8, column 3.
        assert_eq!(position(text, 8), (1, 3));
        // Past the end, or inside a character, is read as the nearest boundary before.
        assert_eq!(position(text, 6), (1, 1));
        assert_eq!(position(text, 99), (2, 0));
    }
}

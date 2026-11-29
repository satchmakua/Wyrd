//! `wyrd lsp`: the Language Server Protocol (3.17) over standard input and output
//! (M28.7, ADR-0031). An editor shows what `wyrd check` says as the code is written, and
//! offers each diagnostic's repair as a quick fix: the repair law (§6.3), one click away.
//! It formats with `wyrd fmt`'s canonical form, comments kept, outlines a module's
//! definitions, and on hover says what a function may perform (M28.8).
//!
//! The protocol is the interface, so this subcommand has no `--json` face of its own:
//! every message it reads and writes is JSON already, framed as LSP frames it.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use serde_json::{json, Value};
use wyrd_syntax::ast::{FnBody, Item};
use wyrd_syntax::{format_item, format_source, lex, parse, Diagnostic, Severity, Span, TokenKind};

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
            (
                "textDocument/formatting"
                | "textDocument/codeAction"
                | "textDocument/hover"
                | "textDocument/documentSymbol",
                Some(id),
            ) => (vec![result(&id, &self.answer(method, &uri, params))], None),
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

    /// The answer to a request about one document. A document the editor never opened
    /// gets the empty answer: no edits, no actions, no hover, no symbols.
    fn answer(&self, method: &str, uri: &str, params: &Value) -> Value {
        let Some(document) = self.documents.get(uri) else {
            return if method == "textDocument/hover" {
                Value::Null
            } else {
                json!([])
            };
        };
        match method {
            "textDocument/formatting" => formatting(&document.text),
            "textDocument/codeAction" => code_actions(uri, document, &params["range"]),
            "textDocument/hover" => {
                hover(&document.text, &params["position"]).unwrap_or(Value::Null)
            }
            _ => symbols(&document.text),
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
            "hoverProvider": true,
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

/// For the name under the cursor, when it is one of the module's own definitions: its
/// signature, and for a function whose row is not written, the row of effects the
/// checker inferred for it. That is what the function may perform, which is the
/// question Wyrd is built to answer. A name after a `.` is a method, a field, or a
/// case, never one of the module's own definitions.
fn hover(text: &str, position: &Value) -> Option<Value> {
    let at = offset(text, point(position));
    let lexed = lex(text);
    let index = lexed.tokens.iter().position(|token| {
        matches!(token.kind, TokenKind::Ident(_))
            && token.span.start as usize <= at
            && at <= token.span.end as usize
    })?;
    if index > 0 && matches!(lexed.tokens[index - 1].kind, TokenKind::Dot) {
        return None;
    }
    let token = &lexed.tokens[index];
    let TokenKind::Ident(name) = &token.kind else {
        return None;
    };
    let parsed = parse(text);
    let item = parsed
        .module
        .items
        .iter()
        .find(|item| item.name() == Some(name.as_str()))?;
    let mut parts = Vec::new();
    match item {
        Item::Fn { sig, span, .. } => {
            let signature = Item::Fn {
                sig: sig.clone(),
                body: FnBody::Signature,
                span: *span,
            };
            parts.push(format!("```wyrd\n{}\n```", format_item(&signature, 0)));
            if !sig.is_effect_annotated() && parsed.is_whole() {
                let checked = wyrd_check::check_module(&parsed.module);
                if let Some(row) = checked.effects_of(name) {
                    let performs = if row.is_empty() {
                        "nothing: it is pure".to_string()
                    } else {
                        format!("`{}`", row.to_vec().join("`, `"))
                    };
                    parts.push(format!("performs {performs} (inferred)"));
                }
            }
        }
        other => parts.push(format!("```wyrd\n{}\n```", format_item(other, 0))),
    }
    Some(json!({
        "contents": { "kind": "markdown", "value": parts.join("\n\n") },
        "range": range(text, token.span),
    }))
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

/// The byte offset of an LSP position in `text`, a line from 0 and a column in UTF-16
/// code units: past the end of a line is its end, past the last line the text's end.
fn offset(text: &str, (line, column): (usize, usize)) -> usize {
    let mut start = 0;
    for _ in 0..line {
        match text[start..].find('\n') {
            Some(newline) => start += newline + 1,
            None => return text.len(),
        }
    }
    let mut units = 0;
    for (at, ch) in text[start..].char_indices() {
        if ch == '\n' || units >= column {
            return start + at;
        }
        units += ch.len_utf16();
    }
    text.len()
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
    use super::{offset, position};

    #[test]
    fn an_offset_is_where_a_position_points() {
        let text = "ab\nx😀y = 1\n";
        assert_eq!(offset(text, (0, 0)), 0);
        assert_eq!(offset(text, (1, 0)), 3);
        assert_eq!(offset(text, (1, 3)), 8);
        // Past a line's end is the line's end; past the last line, the text's end.
        assert_eq!(offset(text, (0, 40)), 2);
        assert_eq!(offset(text, (9, 0)), text.len());
        for at in [0, 3, 8, 12] {
            assert_eq!(offset(text, position(text, u32::try_from(at).unwrap())), at);
        }
    }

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

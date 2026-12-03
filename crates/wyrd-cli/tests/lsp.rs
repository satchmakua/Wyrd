//! `wyrd lsp` (M28.7, ADR-0031), driven as an editor drives it: LSP frames over the
//! binary's standard input and output.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

/// An editor, as far as the protocol goes.
struct Editor {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: i64,
    /// Notifications that arrived while a response was awaited.
    waiting: VecDeque<Value>,
}

impl Editor {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wyrd"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn wyrd lsp");
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Editor {
            child,
            input,
            output,
            next_id: 0,
            waiting: VecDeque::new(),
        }
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.input.flush().unwrap();
    }

    fn read(&mut self) -> Value {
        let mut length = None;
        loop {
            let mut line = String::new();
            assert!(
                self.output.read_line(&mut line).unwrap() > 0,
                "the server stopped"
            );
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                length = value.trim().parse::<usize>().ok();
            }
        }
        let mut body = vec![0; length.expect("a Content-Length header")];
        self.output.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).expect("a JSON body")
    }

    fn notify(&mut self, method: &str, params: Value) {
        let mut message = json!({ "jsonrpc": "2.0", "method": method });
        message["params"] = params;
        self.send(&message);
    }

    /// Send a request and give its response, keeping any notification on the way.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        message["params"] = params;
        self.send(&message);
        loop {
            let message = self.read();
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.waiting.push_back(message);
        }
    }

    /// The next notification of `method`.
    fn next(&mut self, method: &str) -> Value {
        if let Some(at) = self.waiting.iter().position(|m| m["method"] == method) {
            return self.waiting.remove(at).unwrap();
        }
        loop {
            let message = self.read();
            if message["method"] == method {
                return message;
            }
            self.waiting.push_back(message);
        }
    }

    fn initialize(&mut self) -> Value {
        let answer = self.request("initialize", json!({ "capabilities": {} }));
        self.notify("initialized", json!({}));
        answer
    }

    /// `shutdown`, then `exit`: the exit code.
    fn stop(mut self) -> Option<i32> {
        let answer = self.request("shutdown", Value::Null);
        assert!(answer["result"].is_null(), "{answer}");
        self.notify("exit", Value::Null);
        self.child.wait().unwrap().code()
    }
}

const URI: &str = "file:///m.wy";

/// A program with a `let mut`, which Wyrd writes `var`.
const MUTABLE: &str = "module m\nfn f() -> Int {\n    let mut total = 0\n    total\n}\n";

/// Apply one LSP edit to `text` (ASCII, so a column is a byte).
fn apply(text: &str, edit: &Value) -> String {
    let offset = |at: &Value| {
        let line = usize::try_from(at["line"].as_u64().unwrap()).unwrap();
        let column = usize::try_from(at["character"].as_u64().unwrap()).unwrap();
        text.split_inclusive('\n')
            .take(line)
            .map(str::len)
            .sum::<usize>()
            + column
    };
    let (start, end) = (
        offset(&edit["range"]["start"]),
        offset(&edit["range"]["end"]),
    );
    format!(
        "{}{}{}",
        &text[..start],
        edit["newText"].as_str().unwrap(),
        &text[end..]
    )
}

#[test]
fn an_editor_sees_what_the_checker_says_and_applies_its_repair() {
    let mut editor = Editor::start();
    let capabilities = editor.initialize()["result"]["capabilities"].clone();
    assert_eq!(
        capabilities["textDocumentSync"]["change"], 1,
        "{capabilities}"
    );
    assert_eq!(capabilities["documentFormattingProvider"], true);
    assert_eq!(
        capabilities["codeActionProvider"]["codeActionKinds"],
        json!(["quickfix"])
    );
    assert_eq!(capabilities["documentSymbolProvider"], true);
    assert_eq!(capabilities["hoverProvider"], true);

    // Opened: what `wyrd check` says, where it says it, with the repair named.
    editor.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": URI, "languageId": "wyrd", "version": 1, "text": MUTABLE } }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(diagnostics.len(), 1, "{published}");
    let found = &diagnostics[0];
    assert_eq!(found["code"], "W0104");
    assert_eq!(found["source"], "wyrd");
    assert_eq!(found["severity"], 1);
    assert_eq!(
        found["range"],
        json!({ "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 11 } })
    );
    assert!(
        found["message"]
            .as_str()
            .unwrap()
            .contains("\nrepair: write `var`"),
        "{found}"
    );
    assert_eq!(published["params"]["version"], 1);

    // The repair as a quick fix; applied, the program checks.
    let actions = editor.request(
        "textDocument/codeAction",
        json!({ "textDocument": { "uri": URI }, "range": found["range"], "context": { "diagnostics": [found] } }),
    )["result"]
        .clone();
    let actions = actions.as_array().unwrap();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0]["kind"], "quickfix");
    assert_eq!(actions[0]["title"], "write `var`");
    let edit = &actions[0]["edit"]["changes"][URI][0];
    let fixed = apply(MUTABLE, edit);
    assert!(fixed.contains("    var total = 0\n"), "{fixed}");

    // Changed to the fixed text: nothing left to say.
    editor.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": URI, "version": 2 }, "contentChanges": [{ "text": fixed }] }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");
    assert_eq!(published["params"]["version"], 2);
    assert_eq!(editor.stop(), Some(0));
}

/// A value whose declared label passes a bound a signature states (M33).
const BOUNDED: &str = "module m\nstruct Site { id: Str, name: Str @ {internal} }\n\
                       fn show(text: Str @ {}) -> Str {\n    text\n}\n\
                       fn main(site: Site) -> Str {\n    show(site.name)\n}\n";

#[test]
fn an_editor_shows_advice_as_a_warning_and_offers_the_edit_that_widens_the_bound() {
    let mut editor = Editor::start();
    editor.initialize();
    editor.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": URI, "languageId": "wyrd", "version": 1, "text": BOUNDED } }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(diagnostics.len(), 1, "{published}");
    let found = &diagnostics[0];
    assert_eq!(found["code"], "W8004");
    // A warning: the program is not rejected for it.
    assert_eq!(found["severity"], 2);
    assert_eq!(
        found["range"],
        json!({ "start": { "line": 6, "character": 9 }, "end": { "line": 6, "character": 18 } })
    );
    assert!(
        found["message"]
            .as_str()
            .unwrap()
            .contains("\nrepair: widen the bound of `text` to `@ {internal}`"),
        "{found}"
    );
    // Hovering the function shows the bound its signature states.
    let hover = editor.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": URI }, "position": { "line": 2, "character": 4 } }),
    )["result"]
        .clone();
    assert_eq!(
        hover["contents"]["value"],
        "```wyrd\nfn show(text: Str @ {}) -> Str\n```\n\nperforms nothing: it is pure (inferred)"
    );
    // The repair as a quick fix; applied, there is nothing left to say.
    let actions = editor.request(
        "textDocument/codeAction",
        json!({ "textDocument": { "uri": URI }, "range": found["range"], "context": { "diagnostics": [found] } }),
    )["result"]
        .clone();
    let actions = actions.as_array().unwrap();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(
        actions[0]["title"],
        "widen the bound of `text` to `@ {internal}`"
    );
    let fixed = apply(BOUNDED, &actions[0]["edit"]["changes"][URI][0]);
    assert!(
        fixed.contains("fn show(text: Str @ {internal}) -> Str {\n"),
        "{fixed}"
    );
    editor.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": URI, "version": 2 }, "contentChanges": [{ "text": fixed }] }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");
    assert_eq!(editor.stop(), Some(0));
}

#[test]
fn an_editor_formats_outlines_and_closes() {
    let mut editor = Editor::start();
    editor.initialize();
    editor.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": URI, "languageId": "wyrd", "version": 1, "text": MUTABLE } }),
    );
    editor.next("textDocument/publishDiagnostics");

    // Formatting: the canonical form, comments kept, as one edit.
    let messy = "module m\n// Why.\nfn f() -> Int {   let x = 1 // the start\n    x }\n";
    editor.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": URI, "version": 3 }, "contentChanges": [{ "text": messy }] }),
    );
    editor.next("textDocument/publishDiagnostics");
    let edits = editor.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": URI }, "options": { "tabSize": 4, "insertSpaces": true } }),
    )["result"]
        .clone();
    let edits = edits.as_array().unwrap();
    assert_eq!(edits.len(), 1, "{edits:?}");
    let formatted = apply(messy, &edits[0]);
    let parsed = wyrd_syntax::parse(messy);
    assert_eq!(formatted, wyrd_syntax::format_source(&parsed.module, messy));
    assert!(
        formatted.contains("// Why.\nfn f() -> Int {\n    let x = 1 // the start\n"),
        "{formatted}"
    );
    // Formatting the canonical text again: nothing to do.
    editor.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": URI, "version": 4 }, "contentChanges": [{ "text": formatted }] }),
    );
    editor.next("textDocument/publishDiagnostics");
    let again = editor.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": URI } }),
    );
    assert_eq!(again["result"], json!([]), "{again}");

    // The outline.
    let symbols = editor.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    assert_eq!(symbols["result"][0]["name"], "f", "{symbols}");
    assert_eq!(symbols["result"][0]["kind"], 12);

    // A method it does not serve is said to be one.
    let definition = editor.request(
        "textDocument/definition",
        json!({ "textDocument": { "uri": URI }, "position": { "line": 0, "character": 0 } }),
    );
    assert_eq!(definition["error"]["code"], -32601, "{definition}");

    // Closed: its diagnostics are cleared.
    editor.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": URI } }),
    );
    let cleared = editor.next("textDocument/publishDiagnostics");
    assert_eq!(cleared["params"]["diagnostics"], json!([]));

    assert_eq!(editor.stop(), Some(0));
}

/// A module whose functions say what they perform: one inferred to print, one inferred
/// pure, and one whose row is written.
const PERFORMING: &str = "module m
struct Point { x: Int, y: Int }
fn greet(name: Str) {
    io.print(\"hello, \" ++ name)
}
fn twice(n: Int) -> Int = n * 2
fn main() uses { io.print } {
    greet(\"you\")
    io.print(twice(2).to_str())
}
";

#[test]
fn hovering_a_function_says_what_it_may_perform() {
    let mut editor = Editor::start();
    editor.initialize();
    editor.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": URI, "languageId": "wyrd", "version": 1, "text": PERFORMING } }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");
    let mut hover = |line: u64, character: u64| {
        editor.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": URI }, "position": { "line": line, "character": character } }),
        )["result"]
            .clone()
    };
    let shown = |hover: &Value| hover["contents"]["value"].as_str().unwrap().to_string();

    // `greet`, where `main` calls it: its signature, and the row the checker inferred.
    let greet = hover(7, 6);
    assert_eq!(greet["contents"]["kind"], "markdown", "{greet}");
    assert_eq!(
        shown(&greet),
        "```wyrd\nfn greet(name: Str)\n```\n\nperforms `io.print` (inferred)"
    );
    assert_eq!(
        greet["range"],
        json!({ "start": { "line": 7, "character": 4 }, "end": { "line": 7, "character": 9 } })
    );
    // `twice` performs nothing; the checker says so.
    assert_eq!(
        shown(&hover(8, 13)),
        "```wyrd\nfn twice(n: Int) -> Int\n```\n\nperforms nothing: it is pure (inferred)"
    );
    // `main` writes its row, and the signature shows it as written.
    assert_eq!(
        shown(&hover(6, 4)),
        "```wyrd\nfn main()\n    uses { io.print }\n```"
    );
    // A struct shows its declaration.
    assert_eq!(
        shown(&hover(1, 8)),
        "```wyrd\nstruct Point { x: Int, y: Int }\n```"
    );
    // Nothing for a method after a `.`, a parameter, or a space.
    assert_eq!(hover(8, 9), Value::Null);
    assert_eq!(hover(2, 10), Value::Null);
    assert_eq!(hover(3, 0), Value::Null);
    assert_eq!(editor.stop(), Some(0));
}

#[test]
fn a_column_is_counted_in_utf_16_as_editors_count_it() {
    let mut editor = Editor::start();
    editor.initialize();
    // `😀` is one character to a person, four bytes to Rust, and two code units to an
    // editor: the undefined name after it starts at column 12, not 11 or 14.
    let text = "module m\nfn g() -> Str {\n    \"😀\" ++ nope\n}\n";
    editor.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": URI, "languageId": "wyrd", "version": 1, "text": text } }),
    );
    let published = editor.next("textDocument/publishDiagnostics");
    let undefined = published["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "W0207")
        .cloned()
        .unwrap_or_else(|| panic!("{published}"));
    assert_eq!(
        undefined["range"]["start"],
        json!({ "line": 2, "character": 12 })
    );
    assert_eq!(
        undefined["range"]["end"],
        json!({ "line": 2, "character": 16 })
    );
    assert_eq!(editor.stop(), Some(0));
}

#[test]
fn the_protocol_is_kept_before_initialize_and_at_exit() {
    // A request before `initialize` is refused, as LSP says.
    let mut editor = Editor::start();
    let early = editor.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    assert_eq!(early["error"]["code"], -32002, "{early}");
    // `exit` without `shutdown` ends with 1.
    editor.notify("exit", Value::Null);
    assert_eq!(editor.child.wait().unwrap().code(), Some(1));
}

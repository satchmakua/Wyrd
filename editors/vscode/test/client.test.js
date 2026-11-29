'use strict';
// The VS Code client against a real `wyrd lsp` (`WYRD` names the binary), with a
// stand-in for VS Code's API: what it shows for a document, the repair it offers and
// applies, formatting, the outline, hover, and a clean stop. crates/wyrd-cli/tests/vscode.rs
// runs it with this build's `wyrd`; by hand: WYRD=<path to wyrd> node --test <this file>

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const connect = require('../client.js');
const { standIn, TextDocument, Position } = require('./stand-in.js');
const { MUTABLE, MESSY, FORMATTED, PERFORMING, GREET, until } = require('./programs.js');

const WYRD = process.env.WYRD || 'wyrd';
const URI = 'file:///m.wy';

/** Apply one edit to ASCII text, where a column is a byte. */
function apply(text, range, newText) {
  const offset = (at) =>
    text
      .split('\n')
      .slice(0, at.line)
      .reduce((sum, line) => sum + line.length + 1, 0) + at.character;
  return text.slice(0, offset(range.start)) + newText + text.slice(offset(range.end));
}

const span = (range) => [range.start.line, range.start.character, range.end.line, range.end.character];

// A failing assertion must not leave the server running, or Node would wait for it.
const STOPPED = { timeout: 60000 };

test('the client shows the checker, applies its repair, formats, outlines, and hovers', STOPPED, async (t) => {
  const editor = standIn({ 'wyrd.path': WYRD });
  const client = connect(editor.api);
  t.after(() => client.deactivate());
  // Open before the client starts, as a file is when VS Code starts the extension for it.
  const document = new TextDocument(URI, MUTABLE);
  editor.api.workspace.textDocuments.push(document);
  client.activate({ subscriptions: [] });
  const [shown] = editor.collections;
  const changed = async (text, what) => {
    const before = shown.published;
    editor.change(document, text);
    await until(() => shown.published > before, what);
  };

  // What `wyrd check` says, where it says it, with its repair named.
  await until(() => shown.get(document.uri), 'diagnostics for the opened document');
  const diagnostics = shown.get(document.uri);
  assert.equal(diagnostics.length, 1);
  const [found] = diagnostics;
  assert.equal(found.code, 'W0104');
  assert.equal(found.source, 'wyrd');
  assert.equal(found.severity, editor.api.DiagnosticSeverity.Error);
  assert.deepEqual(span(found.range), [2, 4, 2, 11]);
  assert.match(found.message, /\nrepair: write `var`$/);

  // The repair as a quick fix; applied, the program checks.
  const actions = await editor.providers.codeActions.provideCodeActions(document, found.range, {
    diagnostics: [found],
  });
  assert.equal(actions.length, 1);
  const [action] = actions;
  assert.equal(action.title, 'write `var`');
  assert.equal(action.kind, editor.api.CodeActionKind.QuickFix);
  assert.equal(action.isPreferred, true);
  assert.equal(action.edit.entries.length, 1);
  const [fix] = action.edit.entries;
  assert.equal(fix.uri, document.uri);
  await changed(apply(document.text, fix.range, fix.newText), 'diagnostics for the fixed program');
  assert.match(document.text, /\n {4}var total = 0\n/);
  assert.deepEqual(shown.get(document.uri), []);

  // Formatting: the canonical form, comments kept, as one edit.
  await changed(MESSY, 'diagnostics for the messy program');
  const edits = await editor.providers.formatting.provideDocumentFormattingEdits(document, {
    tabSize: 4,
    insertSpaces: true,
  });
  assert.equal(edits.length, 1);
  const formatted = apply(MESSY, edits[0].range, edits[0].newText);
  assert.equal(formatted, FORMATTED);
  await changed(formatted, 'diagnostics for the formatted program');
  assert.deepEqual(
    await editor.providers.formatting.provideDocumentFormattingEdits(document, { tabSize: 4, insertSpaces: true }),
    [],
  );

  // The outline: VS Code counts a function's kind as 11 (LSP, 12).
  const symbols = await editor.providers.symbols.provideDocumentSymbols(document);
  assert.deepEqual(
    symbols.map((s) => [s.name, s.kind, s.detail]),
    [['f', 11, 'fn']],
  );

  // Hover: a function's signature, and what the checker found it may perform.
  await changed(PERFORMING, 'diagnostics for the performing program');
  assert.deepEqual(shown.get(document.uri), []);
  const greet = await editor.providers.hover.provideHover(document, new Position(7, 6));
  assert.equal(greet.contents[0].value, GREET);
  assert.deepEqual(span(greet.range), [7, 4, 7, 9]);
  const twice = await editor.providers.hover.provideHover(document, new Position(8, 13));
  assert.match(twice.contents[0].value, /performs nothing: it is pure \(inferred\)$/);
  assert.equal(await editor.providers.hover.provideHover(document, new Position(3, 0)), undefined);

  // Closed: its diagnostics go, and the server clears them too.
  const before = shown.published;
  editor.close(document);
  await until(() => shown.published > before, 'the cleared diagnostics');
  assert.deepEqual(shown.get(document.uri), []);

  // Stopped: `shutdown`, then `exit`, and the server ends with 0, having said nothing.
  assert.equal(await client.deactivate(), 0);
  assert.deepEqual(editor.messages, []);
});

test('a wyrd that cannot be started is said so, with the setting that fixes it', STOPPED, async (t) => {
  const editor = standIn({ 'wyrd.path': path.join(__dirname, 'no-such-wyrd') });
  const client = connect(editor.api);
  t.after(() => client.deactivate());
  client.activate({ subscriptions: [] });
  await until(() => editor.messages.length > 0, 'message');
  assert.equal(editor.messages.length, 1);
  assert.match(editor.messages[0], /could not start/);
  assert.match(editor.messages[0], /`wyrd\.path`/);
  // A provider answers nothing, rather than failing.
  const document = new TextDocument(URI, MUTABLE);
  assert.equal(await editor.providers.hover.provideHover(document, new Position(0, 0)), undefined);
  assert.deepEqual(await editor.providers.symbols.provideDocumentSymbols(document), []);
  assert.equal(await client.deactivate(), null);
});

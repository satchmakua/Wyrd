'use strict';
// The client inside VS Code itself (M28.8). VS Code runs this as the extension's test
// (`--extensionTestsPath`), started by the ignored test in crates/wyrd-cli/tests/vscode.rs
// on a profile of its own whose `wyrd.path` is the build's `wyrd`. Through VS Code's own
// commands it waits for the checker's diagnostic, applies its quick fix, formats,
// outlines, and hovers. It writes what it saw to the file WYRD_VSCODE_RESULT names, and a
// failed check fails the run.

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vscode = require('vscode');

const { MUTABLE, MESSY, FORMATTED, PERFORMING, GREET, until } = require('./programs.js');

/** Replace a document's whole text, as typing over it would. */
async function replace(document, text) {
  const edit = new vscode.WorkspaceEdit();
  edit.replace(document.uri, new vscode.Range(0, 0, document.lineCount, 0), text);
  assert.ok(await vscode.workspace.applyEdit(edit), 'the edit is applied');
}

const span = (range) => [range.start.line, range.start.character, range.end.line, range.end.character];

async function run() {
  const file = path.join(process.env.WYRD_VSCODE_FOLDER, 'm.wy');
  fs.writeFileSync(file, MUTABLE);
  const uri = vscode.Uri.file(file);
  const document = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(document);
  const extension = vscode.extensions.getExtension('satchmakua.wyrd');
  const seen = { language: document.languageId, extension: extension ? extension.id : null };

  try {
    // The checker's diagnostic, with its repair named.
    await until(() => vscode.languages.getDiagnostics(uri).length > 0, 'diagnostic', 30000);
    seen.active = extension.isActive;
    const [found] = vscode.languages.getDiagnostics(uri);
    seen.diagnostic = {
      code: found.code,
      source: found.source,
      severity: found.severity,
      range: span(found.range),
      message: found.message,
    };

    // Its repair, as VS Code offers it; applied, nothing is left to say.
    const actions = await vscode.commands.executeCommand('vscode.executeCodeActionProvider', uri, found.range);
    seen.actions = actions.map((action) => action.title);
    const fix = actions.find((action) => action.title === 'write `var`');
    assert.ok(fix, 'the repair is offered as a quick fix');
    assert.ok(await vscode.workspace.applyEdit(fix.edit), 'the quick fix is applied');
    await until(() => vscode.languages.getDiagnostics(uri).length === 0, 'clean check after the fix', 30000);
    seen.fixed = document.getText();

    // Formatting, as Format Document does it.
    await replace(document, MESSY);
    const edits = await vscode.commands.executeCommand('vscode.executeFormatDocumentProvider', uri, {
      tabSize: 4,
      insertSpaces: true,
    });
    const formatting = new vscode.WorkspaceEdit();
    formatting.set(uri, edits);
    assert.ok(await vscode.workspace.applyEdit(formatting), 'the formatting is applied');
    seen.formatted = document.getText();

    // The outline.
    const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', uri);
    seen.symbols = symbols.map((symbol) => symbol.name);

    // Hover over `greet`, where `main` calls it.
    await replace(document, PERFORMING);
    const hovers = await vscode.commands.executeCommand('vscode.executeHoverProvider', uri, new vscode.Position(7, 6));
    seen.hover = hovers.flatMap((hover) => hover.contents.map((part) => (typeof part === 'string' ? part : part.value)));
    await document.save();
  } finally {
    fs.writeFileSync(process.env.WYRD_VSCODE_RESULT, JSON.stringify(seen, null, 2));
  }

  assert.equal(seen.language, 'wyrd');
  assert.equal(seen.diagnostic.code, 'W0104');
  assert.equal(seen.diagnostic.source, 'wyrd');
  assert.equal(seen.diagnostic.severity, vscode.DiagnosticSeverity.Error);
  assert.deepEqual(seen.diagnostic.range, [2, 4, 2, 11]);
  assert.match(seen.diagnostic.message, /\nrepair: write `var`$/);
  assert.match(seen.fixed, /\n {4}var total = 0\n/);
  assert.equal(seen.formatted, FORMATTED);
  assert.deepEqual(seen.symbols, ['f']);
  assert.ok(seen.hover.includes(GREET), seen.hover.join('\n---\n'));
}

module.exports = { run };

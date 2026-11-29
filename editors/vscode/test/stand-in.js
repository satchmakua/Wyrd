'use strict';
// A stand-in for the part of VS Code's API the client uses. It builds the same kinds of
// values and keeps what the client registers and listens for, so that a test can play
// the editor: open a document, change it, ask a provider, read the diagnostics shown.

class Position {
  constructor(line, character) {
    this.line = line;
    this.character = character;
  }
}

class Range {
  constructor(startLine, startCharacter, endLine, endCharacter) {
    this.start = new Position(startLine, startCharacter);
    this.end = new Position(endLine, endCharacter);
  }
}

class Uri {
  constructor(text) {
    this.text = text;
  }

  static parse(text) {
    return new Uri(text);
  }

  toString() {
    return this.text;
  }
}

class Diagnostic {
  constructor(range, message, severity) {
    this.range = range;
    this.message = message;
    this.severity = severity;
  }
}

class TextEdit {
  constructor(range, newText) {
    this.range = range;
    this.newText = newText;
  }

  static replace(range, newText) {
    return new TextEdit(range, newText);
  }
}

class WorkspaceEdit {
  constructor() {
    this.entries = [];
  }

  replace(uri, range, newText) {
    this.entries.push({ uri, range, newText });
  }
}

class CodeAction {
  constructor(title, kind) {
    this.title = title;
    this.kind = kind;
  }
}

class DocumentSymbol {
  constructor(name, detail, kind, range, selectionRange) {
    Object.assign(this, { name, detail, kind, range, selectionRange });
  }
}

class MarkdownString {
  constructor(value) {
    this.value = value;
  }
}

class Hover {
  constructor(contents, range) {
    this.contents = Array.isArray(contents) ? contents : [contents];
    this.range = range;
  }
}

/** A diagnostic collection that counts each time it is given a document's list. */
class DiagnosticCollection {
  constructor(name) {
    this.name = name;
    this.lists = new Map();
    this.published = 0;
  }

  set(uri, diagnostics) {
    this.lists.set(uri.toString(), diagnostics);
    this.published += 1;
  }

  get(uri) {
    return this.lists.get(uri.toString());
  }

  delete(uri) {
    this.lists.delete(uri.toString());
  }

  clear() {
    this.lists.clear();
  }

  dispose() {
    this.lists.clear();
  }
}

/** A document, as the client reads one. */
class TextDocument {
  constructor(uri, text, languageId = 'wyrd') {
    this.uri = Uri.parse(uri);
    this.text = text;
    this.languageId = languageId;
    this.version = 1;
  }

  getText() {
    return this.text;
  }
}

/** A fresh editor, with `settings` as its configuration (`{ 'wyrd.path': … }`). */
function standIn(settings = {}) {
  const editor = {
    providers: {},
    listeners: { open: [], change: [], close: [], configuration: [] },
    collections: [],
    messages: [],
    output: [],
  };
  const listen = (list) => (listener) => {
    list.push(listener);
    return { dispose: () => list.splice(list.indexOf(listener), 1) };
  };
  const register = (name) => (selector, provider) => {
    editor.providers[name] = provider;
    return { dispose: () => delete editor.providers[name] };
  };
  const say = (message) => {
    editor.messages.push(message);
    return Promise.resolve(undefined);
  };
  editor.api = {
    Position,
    Range,
    Uri,
    Diagnostic,
    TextEdit,
    WorkspaceEdit,
    CodeAction,
    DocumentSymbol,
    MarkdownString,
    Hover,
    DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2, Hint: 3 },
    CodeActionKind: { QuickFix: { value: 'quickfix' } },
    workspace: {
      textDocuments: [],
      getConfiguration: (section) => ({
        get: (key, fallback) => {
          const name = `${section}.${key}`;
          return name in settings ? settings[name] : fallback;
        },
      }),
      onDidOpenTextDocument: listen(editor.listeners.open),
      onDidChangeTextDocument: listen(editor.listeners.change),
      onDidCloseTextDocument: listen(editor.listeners.close),
      onDidChangeConfiguration: listen(editor.listeners.configuration),
    },
    languages: {
      createDiagnosticCollection: (name) => {
        const collection = new DiagnosticCollection(name);
        editor.collections.push(collection);
        return collection;
      },
      registerDocumentFormattingEditProvider: register('formatting'),
      registerCodeActionsProvider: register('codeActions'),
      registerDocumentSymbolProvider: register('symbols'),
      registerHoverProvider: register('hover'),
    },
    window: {
      showErrorMessage: say,
      showInformationMessage: say,
      createOutputChannel: () => ({
        append: (text) => editor.output.push(text),
        appendLine: (text) => editor.output.push(`${text}\n`),
        dispose() {},
      }),
    },
  };

  // Playing the editor.
  const fire = (list, value) => {
    for (const listener of [...list]) listener(value);
  };
  editor.open = (document) => {
    editor.api.workspace.textDocuments.push(document);
    fire(editor.listeners.open, document);
  };
  editor.change = (document, text) => {
    document.text = text;
    document.version += 1;
    fire(editor.listeners.change, { document, contentChanges: [] });
  };
  editor.close = (document) => {
    const open = editor.api.workspace.textDocuments;
    open.splice(open.indexOf(document), 1);
    fire(editor.listeners.close, document);
  };
  return editor;
}

module.exports = { standIn, TextDocument, Position, Range };

'use strict';
// The Wyrd client for VS Code (M28.8, ADR-0032). It starts `wyrd lsp` and connects it
// to the editor: the checker's diagnostics as the code is written, each repair offered
// as a quick fix, formatting, the outline, and on hover what a function may perform.
//
// It needs nothing beyond VS Code and Node: the protocol's framing is written out here.
// It is handed VS Code's API rather than requiring it, so a test can hand it a stand-in.

const { spawn } = require('child_process');

const VERSION = require('./package.json').version;

/** What the client can take from the server, told to it on `initialize`. */
const CAPABILITIES = {
  general: { positionEncodings: ['utf-16'] },
  textDocument: {
    synchronization: { didSave: false },
    publishDiagnostics: { versionSupport: true },
    formatting: {},
    codeAction: {
      isPreferredSupport: true,
      codeActionLiteralSupport: { codeActionKind: { valueSet: ['quickfix'] } },
    },
    documentSymbol: { hierarchicalDocumentSymbolSupport: true },
    hover: { contentFormat: ['markdown'] },
  },
};

/** How long a stopping server has to answer `shutdown` and to exit. */
const STOP_MS = 2000;

/** One connection to the server, over its standard input and output. */
class Connection {
  constructor(child, notified, log) {
    this.child = child;
    this.notified = notified;
    this.log = log;
    this.buffer = Buffer.alloc(0);
    this.nextId = 0;
    this.waiting = new Map();
    child.stdout.on('data', (chunk) => this.receive(chunk));
  }

  /** Write one message; false when the server can no longer be written to. */
  send(message) {
    const stdin = this.child.stdin;
    if (!stdin || stdin.destroyed || !stdin.writable) return false;
    const body = Buffer.from(JSON.stringify(message), 'utf8');
    stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii'), body]));
    return true;
  }

  request(method, params) {
    this.nextId += 1;
    const id = this.nextId;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      if (!this.send({ jsonrpc: '2.0', id, method, params })) {
        this.waiting.delete(id);
        reject(new Error('the language server is not running'));
      }
    });
  }

  notify(method, params) {
    this.send({ jsonrpc: '2.0', method, params });
  }

  /** Read whole messages out of what has arrived: a header, a blank line, the body. */
  receive(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    for (;;) {
      const blank = this.buffer.indexOf('\r\n\r\n');
      if (blank < 0) return;
      const header = this.buffer.subarray(0, blank).toString('ascii');
      const length = Number((/Content-Length:\s*(\d+)/i.exec(header) || [])[1] || 0);
      const start = blank + 4;
      if (this.buffer.length < start + length) return;
      const body = this.buffer.subarray(start, start + length).toString('utf8');
      this.buffer = this.buffer.subarray(start + length);
      let message;
      try {
        message = JSON.parse(body);
      } catch (error) {
        this.log(`a message that is not JSON: ${error.message}`);
        continue;
      }
      this.dispatch(message);
    }
  }

  dispatch(message) {
    if (message.method === undefined) {
      const waiting = this.waiting.get(message.id);
      if (!waiting) return;
      this.waiting.delete(message.id);
      if (message.error) {
        waiting.reject(new Error(`${message.error.message} (${message.error.code})`));
      } else {
        waiting.resolve(message.result);
      }
    } else if (message.id === undefined) {
      this.notified(message.method, message.params);
    } else {
      // A request from the server: this client serves none.
      this.send({
        jsonrpc: '2.0',
        id: message.id,
        error: { code: -32601, message: `\`${message.method}\` is not served` },
      });
    }
  }

  /** The server has gone: every request still waiting fails. */
  close(reason) {
    for (const waiting of this.waiting.values()) waiting.reject(reason);
    this.waiting.clear();
  }
}

/** `promise`, or a failure once `ms` have passed. */
function within(promise, ms) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`no answer in ${ms} ms`)), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

/** The client, made from VS Code's API (`vscode`). */
module.exports = function connect(vscode) {
  // VS Code's severities count from Error = 0; LSP's count from Error = 1.
  const SEVERITIES = ['Error', 'Warning', 'Information', 'Hint'];

  const toRange = (r) => new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
  const fromRange = (r) => ({
    start: { line: r.start.line, character: r.start.character },
    end: { line: r.end.line, character: r.end.character },
  });

  function toDiagnostic(d) {
    const severity = vscode.DiagnosticSeverity[SEVERITIES[(d.severity || 1) - 1]];
    const shown = new vscode.Diagnostic(toRange(d.range), d.message, severity);
    if (d.code !== undefined) shown.code = d.code;
    shown.source = d.source || 'wyrd';
    return shown;
  }

  const fromDiagnostic = (d) => ({
    range: fromRange(d.range),
    severity: (d.severity || 0) + 1,
    code: typeof d.code === 'object' && d.code !== null ? d.code.value : d.code,
    source: d.source,
    message: d.message,
  });

  let running = null;

  /** Start the server and connect it to the editor. */
  function activate(context) {
    const command = vscode.workspace.getConfiguration('wyrd').get('path') || 'wyrd';
    const output = vscode.window.createOutputChannel('Wyrd');
    const shown = vscode.languages.createDiagnosticCollection('wyrd');
    // The documents the server has open, by URI as sent.
    const documents = new Map();
    let stopping = false;
    let told = false;
    const fail = (message) => {
      if (stopping || told) return;
      told = true;
      vscode.window.showErrorMessage(message);
    };

    const child = spawn(command, ['lsp'], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    let ended;
    const exited = new Promise((resolve) => {
      ended = resolve;
    });
    let gone = false;
    const settle = (code) => {
      gone = true;
      connection.close(new Error('the language server stopped'));
      ended(code);
    };

    const notified = (method, params) => {
      if (method === 'textDocument/publishDiagnostics') {
        const uri = documents.get(params.uri) || vscode.Uri.parse(params.uri);
        shown.set(uri, params.diagnostics.map(toDiagnostic));
      } else if (method === 'window/logMessage' || method === 'window/showMessage') {
        output.appendLine(params.message);
      }
    };
    const connection = new Connection(child, notified, (line) => output.appendLine(line));

    child.on('error', (error) => {
      output.appendLine(`could not start \`${command} lsp\`: ${error.message}`);
      fail(
        `Wyrd: could not start \`${command} lsp\` (${error.message}). Set \`wyrd.path\` ` +
          'to the wyrd binary, then reload the window.',
      );
      settle(null);
    });
    child.on('exit', (code, signal) => {
      fail(
        `Wyrd: the language server stopped (${signal || `exit ${code}`}). ` +
          'Reload the window to start it again.',
      );
      settle(code);
    });
    // A server that has gone cannot be written to; that is reported above, not here.
    child.stdin.on('error', (error) => output.appendLine(`writing to the server: ${error.message}`));
    child.stderr.on('data', (chunk) => output.append(chunk.toString('utf8')));

    const ready = connection
      .request('initialize', {
        processId: process.pid,
        clientInfo: { name: 'Wyrd for VS Code', version: VERSION },
        rootUri: null,
        capabilities: CAPABILITIES,
      })
      .then(() => connection.notify('initialized', {}));
    ready.catch(() => {});

    // Everything waits for `initialize`; each callback on `ready` runs in the order it
    // was added, so the server reads the editor's messages in the order they were made.
    const tell = (method, params) => {
      ready.then(() => connection.notify(method, params), () => {});
    };
    const ask = (method, params) =>
      ready
        .then(() => connection.request(method, params))
        .catch((error) => {
          output.appendLine(`${method}: ${error.message}`);
          return null;
        });
    const identify = (document) => ({ uri: document.uri.toString() });

    function open(document) {
      const uri = document.uri.toString();
      if (document.languageId !== 'wyrd' || documents.has(uri)) return;
      documents.set(uri, document.uri);
      tell('textDocument/didOpen', {
        textDocument: { uri, languageId: 'wyrd', version: document.version, text: document.getText() },
      });
    }
    function change(event) {
      const { document } = event;
      const uri = document.uri.toString();
      if (!documents.has(uri)) return;
      // The whole text, every time: the server asks for full synchronization.
      tell('textDocument/didChange', {
        textDocument: { uri, version: document.version },
        contentChanges: [{ text: document.getText() }],
      });
    }
    function close(document) {
      const uri = document.uri.toString();
      if (!documents.delete(uri)) return;
      tell('textDocument/didClose', { textDocument: { uri } });
      shown.delete(document.uri);
    }

    function toCodeAction(a) {
      const action = new vscode.CodeAction(a.title, vscode.CodeActionKind.QuickFix);
      action.isPreferred = Boolean(a.isPreferred);
      action.diagnostics = (a.diagnostics || []).map(toDiagnostic);
      const edit = new vscode.WorkspaceEdit();
      for (const [uri, edits] of Object.entries((a.edit && a.edit.changes) || {})) {
        const target = documents.get(uri) || vscode.Uri.parse(uri);
        for (const e of edits) edit.replace(target, toRange(e.range), e.newText);
      }
      action.edit = edit;
      return action;
    }
    // VS Code counts symbol kinds from File = 0; LSP counts them from File = 1.
    const toSymbol = (s) =>
      new vscode.DocumentSymbol(s.name, s.detail || '', s.kind - 1, toRange(s.range), toRange(s.selectionRange));
    function toHover(h) {
      if (!h) return undefined;
      const value = typeof h.contents === 'string' ? h.contents : h.contents.value;
      return new vscode.Hover(new vscode.MarkdownString(value), h.range ? toRange(h.range) : undefined);
    }

    const selector = { language: 'wyrd' };
    context.subscriptions.push(
      shown,
      output,
      vscode.workspace.onDidOpenTextDocument(open),
      vscode.workspace.onDidChangeTextDocument(change),
      vscode.workspace.onDidCloseTextDocument(close),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration('wyrd.path')) {
          vscode.window.showInformationMessage('Wyrd: reload the window to use the new `wyrd.path`.');
        }
      }),
      vscode.languages.registerDocumentFormattingEditProvider(selector, {
        provideDocumentFormattingEdits: (document, options) =>
          ask('textDocument/formatting', {
            textDocument: identify(document),
            options: { tabSize: options.tabSize, insertSpaces: options.insertSpaces },
          }).then((edits) => (edits || []).map((e) => vscode.TextEdit.replace(toRange(e.range), e.newText))),
      }),
      vscode.languages.registerCodeActionsProvider(
        selector,
        {
          provideCodeActions: (document, range, context) =>
            ask('textDocument/codeAction', {
              textDocument: identify(document),
              range: fromRange(range),
              context: { diagnostics: ((context && context.diagnostics) || []).map(fromDiagnostic) },
            }).then((actions) => (actions || []).map(toCodeAction)),
        },
        { providedCodeActionKinds: [vscode.CodeActionKind.QuickFix] },
      ),
      vscode.languages.registerDocumentSymbolProvider(selector, {
        provideDocumentSymbols: (document) =>
          ask('textDocument/documentSymbol', { textDocument: identify(document) }).then((symbols) =>
            (symbols || []).map(toSymbol),
          ),
      }),
      vscode.languages.registerHoverProvider(selector, {
        provideHover: (document, position) =>
          ask('textDocument/hover', {
            textDocument: identify(document),
            position: { line: position.line, character: position.character },
          }).then(toHover),
      }),
    );
    for (const document of vscode.workspace.textDocuments) open(document);

    /** `shutdown`, then `exit`: the server's exit code, or null if it never ran. */
    function stop() {
      stopping = true;
      if (gone) return exited;
      return ready
        .then(() => within(connection.request('shutdown', null), STOP_MS))
        .then(() => connection.notify('exit', null))
        .catch((error) => output.appendLine(`stopping the server: ${error.message}`))
        .then(() => within(exited, STOP_MS))
        .catch(() => {
          child.kill();
          return null;
        });
    }
    running = { stop };
  }

  function deactivate() {
    const stopping = running ? running.stop() : Promise.resolve(null);
    running = null;
    return stopping;
  }

  return { activate, deactivate };
};

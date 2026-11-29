# Wyrd in an editor

Two pieces:

- **`wyrd lsp`**, a language server. It gives `wyrd check`'s diagnostics as the code is
  written and offers each diagnostic's repair as a quick fix. It formats in canonical
  form with comments kept, outlines the module's definitions, and on hover shows a
  definition's signature and what the checker found a function may perform. It speaks
  the Language Server Protocol (3.17) on standard input and output, so any editor with an
  LSP client can use it ([ADR-0031](../docs/adr/0031-editor-support.md)).
- **[`vscode/`](vscode)**, the VS Code extension: a client that starts `wyrd lsp` and
  connects all of that, with no dependencies beyond VS Code and Node, plus highlighting,
  bracket matching, and comment toggling for `.wy` files
  ([ADR-0032](../docs/adr/0032-the-vscode-client-and-hover.md)). A test holds the
  grammar's keywords to the lexer's, and another drives the client against the real
  server.

## VS Code

A release carries the extension as `wyrd-vscode-<version>.vsix`. Install it with:

```bash
code --install-extension wyrd-vscode-0.1.0.vsix
```

From a checkout, pack it first, with Python 3 and nothing else:

```bash
python scripts/package.py vsix dist
code --install-extension dist/wyrd-vscode-0.1.0.vsix
```

The extension runs `wyrd lsp`, finding `wyrd` on `PATH`. If it is somewhere else, set
**`wyrd.path`** to its full path in the settings, then reload the window. If `wyrd`
cannot be started, the extension says so, naming that setting.

To work on the extension itself, run it from the source tree, without installing it:
`code --extensionDevelopmentPath=editors/vscode`.

## Neovim (0.11 and later)

```lua
vim.filetype.add({ extension = { wy = "wyrd" } })
vim.lsp.config("wyrd", {
  cmd = { "wyrd", "lsp" },
  filetypes = { "wyrd" },
  root_markers = { ".git" },
})
vim.lsp.enable("wyrd")
```

## Helix

In `languages.toml`:

```toml
[[language]]
name = "wyrd"
scope = "source.wyrd"
file-types = ["wy"]
roots = [".git"]
language-servers = ["wyrd"]

[language-server.wyrd]
command = "wyrd"
args = ["lsp"]
```

## How it is tested

`crates/wyrd-cli/tests/lsp.rs` drives `wyrd lsp` as an editor does, over its standard
input and output. `crates/wyrd-cli/tests/vscode.rs` runs the VS Code client under Node
against the real server, with a stand-in for VS Code's API
(`vscode/test/client.test.js`); CI requires it. The same flow inside VS Code itself is
an ignored test, run on demand with `cargo test -p wyrd-cli --test vscode -- --ignored`,
which opens a VS Code window on a profile of its own. `crates/wyrd-cli/tests/editor.rs`
checks the grammar, the manifest, and the `.vsix`.

The Neovim and Helix settings follow those editors' documentation and have not been
tried here. `wyrd` must be on `PATH`; otherwise give its full path as the command.

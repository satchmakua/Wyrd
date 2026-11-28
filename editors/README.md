# Wyrd in an editor

Two pieces:

- **`wyrd lsp`**, a language server: `wyrd check`'s diagnostics as the code is written,
  each diagnostic's repair as a quick fix, formatting in canonical form with comments
  kept, and an outline of the module's definitions. It speaks the Language Server
  Protocol (3.17) on standard input and output, so any editor with an LSP client can
  use it ([ADR-0031](../docs/adr/0031-editor-support.md)).
- **[`vscode/`](vscode)**, highlighting, bracket matching, and comment toggling for `.wy`
  files: a TextMate grammar, with no code and no dependencies. A test holds its keywords
  to the lexer's.

## VS Code

Copy the `vscode` directory into your extensions directory, under any name, and reload
the window:

```bash
cp -r editors/vscode ~/.vscode/extensions/wyrd           # Windows: %USERPROFILE%\.vscode\extensions\wyrd
```

That gives highlighting. VS Code talks to a language server through an extension of its
own, and this directory ships none yet. Until it does, `wyrd lsp` needs a generic LSP
client extension in VS Code.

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

The protocol is held by `crates/wyrd-cli/tests/lsp.rs`, which drives `wyrd lsp` as an
editor does. The Neovim and Helix settings follow those editors' documentation and have
not been tried here. `wyrd` must be on `PATH`; otherwise give its full path as the
command.

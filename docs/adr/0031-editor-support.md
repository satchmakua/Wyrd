# 31. Editor support: a language server, and a grammar

- **Status:** Accepted. Hover and a VS Code client followed in
  [ADR-0032](0032-the-vscode-client-and-hover.md).
- **Date:** 2026-11-28

## Context

The design's Phase 0 lists an LSP skeleton among the kernel's deliverables (§17). It was
never built: the toolchain was built for agents, and agents use the CLI. But a person
reads and edits Wyrd too, if only to review what a model wrote, and without an editor's
help every diagnostic means a trip to the terminal. Wyrd's diagnostics carry
machine-applicable repairs, and that is exactly the shape of an editor's quick fix.
Until M28.6, formatting from an editor would have erased a file's comments, but now
`wyrd fmt` keeps them (ADR-0030).

## Decision

**`wyrd lsp` serves the Language Server Protocol (3.17) on standard input and output:
`wyrd check`'s diagnostics as the code changes, each repair as a quick fix, formatting
in canonical form, and an outline. `editors/vscode` is a declarative VS Code extension
that highlights Wyrd, and a test holds its keywords to the lexer's.**

- **Diagnostics.** Each open document is checked as `wyrd check` checks a file, by the
  same function (`diagnostics_of`), on open and on every change; the text is synced in
  full. A diagnostic carries its code, its severity, and `source: "wyrd"`. Its message
  ends `repair: …` on a second line, so an editor without quick fixes still says what
  would fix it.
- **Quick fixes.** `textDocument/codeAction` answers, for each diagnostic with a repair
  that touches the asked range, a `quickfix` whose edit is the repair's: the same span
  and the same replacement `wyrd check --json` reports. The server answers from its own
  diagnostics, not from the ones the editor echoes back.
- **Formatting.** One edit, the whole document in canonical form with its comments. A
  document that does not parse, or is canonical already, gets none.
- **Outline.** `textDocument/documentSymbol` lists functions, structs, enums, traits,
  and capabilities.
- **Positions** count lines from 0 and columns in UTF-16 code units, the protocol's
  default, which editors use unless they negotiate otherwise.
- **The protocol's rules.** A request before `initialize` is refused (`-32002`) and so
  is one after `shutdown` (`-32600`). A method it does not serve gets `-32601`. `exit`
  ends the process with 0 after `shutdown` and with 1 without one.
- **No `--json` face.** Every message the server reads and writes is already JSON, in a
  published protocol. That protocol is its stable interface, as `wyrd.<cmd>.v0` is for
  the other subcommands.
- **The grammar.** A TextMate grammar (`source.wyrd`), a language configuration
  (comments, brackets, indentation), and a manifest, with no code and no dependencies.
  It highlights keywords, the effect row, `???`, strings, numbers, types, and
  definitions. The lexer's keywords are now a table, `KEYWORDS`, which the lexer reads.
  A test requires the grammar's keywords to equal it.
- **`wyrd fmt --write`** writes the canonical form back to the file, and leaves a file
  that does not parse untouched. `wyrd.fmt.v0` gains `written`.

## Alternatives considered

- **A VS Code extension with its own language client.** VS Code reaches a language
  server through an extension, normally built on `vscode-languageclient`, an npm package
  with dependencies of its own. The extension here stays declarative, so there is
  nothing to install and nothing to audit, and editors with a built-in client (Neovim,
  Helix) run `wyrd lsp` directly. A client for VS Code is the next step, not part of
  this one.
- **A library for the protocol** (`tower-lsp`, `lsp-server`). The server needs five
  requests and four notifications, framed by a header. Hand-written, that is a few
  hundred lines over `serde_json`, which the workspace already has. A framework would
  bring an async runtime with it, and the dependency set is deliberately lean.
- **Incremental synchronization.** Checking a module takes milliseconds, so the whole
  text on each change costs nothing worth saving, and it leaves no edit to apply wrong.

## Consequences

- An editor connected to `wyrd lsp` shows the diagnostic `wyrd check` would, at the
  same place, and applies its repair with one action. The protocol test drives the
  binary through that, and the result of the fix checks.
- The release archives carry `editors/`.
- **What it is not.**
  - No hover, completion, go-to-definition, or rename.
  - No VS Code language client: in VS Code the grammar gives highlighting only.
  - The Neovim and Helix settings in `editors/README.md` follow those editors'
    documentation and have not been tried here. The protocol itself is held by the test.
  - One document at a time: a module that uses another is checked as `wyrd check`
    checks it, alone.

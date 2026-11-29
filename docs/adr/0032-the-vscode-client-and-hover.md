# 32. The VS Code client, and hover

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

[ADR-0031](0031-editor-support.md) gave Wyrd a language server and left VS Code with
highlighting only. VS Code reaches a language server through an extension, and the usual
one is built on `vscode-languageclient`, an npm package with dependencies of its own,
which the declarative extension avoided. It also left hover out. Hover is where an
editor can show what Wyrd's checker knows and most languages' checkers do not: what a
function may perform.

## Decision

**`editors/vscode` carries a language client written against VS Code's API and Node's
standard library alone. It starts `wyrd lsp` and connects diagnostics, quick fixes,
formatting, the outline, and hover. `wyrd lsp` answers hover with a definition's
signature and, for a function whose row is not written, the row the checker inferred.**

- **The client** (`client.js`). It spawns `wyrd.path` (by default `wyrd`, found on
  `PATH`) with `lsp`, and frames the protocol by hand: a `Content-Length` header, a
  blank line, the JSON. Nothing is sent before `initialize` is answered, and every
  message after it goes in the order the editor made it, because each waits on the same
  promise. Documents of the language `wyrd` are opened, changed with their whole text,
  and closed. Published diagnostics go to a diagnostic collection. The formatting, code
  action, document symbol, and hover providers each ask the server and convert its
  answer: VS Code counts severities and symbol kinds from 0, LSP from 1.
- **Failures are said once, with what fixes them.** A `wyrd` that cannot be started is
  reported with the setting to change, `wyrd.path`. A server that stops is reported
  with the way to start it again, reloading the window. Either way the providers answer
  nothing rather than fail. Stopping sends `shutdown`, then `exit`, and kills the server
  only if it has not exited within two seconds.
- **The API is handed in.** `extension.js` gives VS Code's API to `client.js`, so a
  test can give it a stand-in instead.
- **Hover.** For the identifier under the cursor, when it names one of the module's
  own definitions and does not follow a `.`, the hover shows:
  - for a function, its signature (with its contracts, and its row if written) in a
    `wyrd` code block. When the row is not written and the module parses whole, the
    hover adds `` performs `io.print` (inferred) ``, or `performs nothing: it is pure
    (inferred)`.
  - for a struct, an enum, a trait, or a capability, its declaration.
- **One setting**, `wyrd.path`. A change to it takes effect when the window is
  reloaded, and the client says so.
- **Installed from a `.vsix`.** VS Code keeps an index of the extensions it has
  installed (`extensions.json`), and once the index exists it ignores a folder copied
  into its extensions directory, under any name. So copying the directory, as ADR-0031
  said to, does not install the extension. `scripts/package.py vsix` packs it instead,
  with Python's standard library: the extension's files beneath `extension/`, its tests
  left out, the license, a package manifest, and the content types. A release carries
  the result, and `code --install-extension` installs it.

## Alternatives considered

- **`vscode-languageclient`.** It is the standard client and maps every feature of the
  protocol. It is also a dependency tree to install, pin, and audit, and a bundling step
  to ship. The server answers six requests and four notifications; mapping those by hand
  takes a few hundred lines with nothing to install. This is the decision to revisit if
  the server grows features the client does not map.
- **`vsce package`**, the standard packer. It is an npm tool, and a `.vsix` is a zip
  with two small files beside the extension's own, which the release script already
  knows how to write.
- **Testing in a downloaded VS Code** (`@vscode/test-electron`). It fetches a VS Code
  build for the test. Instead, the client's test hands it a stand-in for VS Code's API,
  plays the editor against the real `wyrd lsp`, and runs in CI. The same flow, through
  VS Code's own commands, runs in an installed VS Code as an ignored test, on demand.
- **Hover by name resolution.** It would be exact where a local shadows a definition,
  but the checker's resolver does not record where each name points. Matching the name
  under the cursor against the module's definitions takes a few lines, and a local named
  like a definition is rare enough to state as a limit.

## Consequences

- In VS Code, a `.wy` file shows the checker's diagnostics as it is written. The light
  bulb applies each repair, Format Document gives the canonical form with its comments,
  the outline lists the definitions, and hover says what a function may perform.
- CI runs the client's test under Node 22. Elsewhere it is skipped, with a notice,
  without Node 18 or later.
- A release carries `wyrd-vscode-<version>.vsix`, and a test holds its entries and its
  `package.json` to the source.
- **What it is not.**
  - Not in the Marketplace or Open VSX. It is installed by copying `editors/vscode`.
  - No completion, go-to-definition, rename, or workspace symbols.
  - Hover covers the module's own definitions. A prelude function or a capability's
    operation (`fs.read`) shows nothing.
  - A local named like one of the module's definitions hovers as that definition.
  - One server for the window. A change to `wyrd.path` waits for a reload.

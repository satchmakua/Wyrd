# 30. Comments beside the tree

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

`wyrd fmt` renders a module's canonical form (§6.1), and it dropped every comment. The
lexer skips `//` comments as trivia, so the tree never held one and the formatter, a pure
function of the tree, had none to print. That was safe only while nothing wrote `fmt`'s
output back: an agent that canonicalizes a file it edits, the use `fmt` is for, would
have erased the file's comments. Comments are where a program says why, and a model
writing Wyrd reads them as much as a person does.

The formatter is not only `fmt`'s. Every definition's content hash is the BLAKE3 of its
canonical rendering (§6.2), and every repair that rewrites code writes its replacement
through the same printer. So a comment that entered the tree, or the printer's output,
would change hashes, which journals and the authorship store record, and diagnostics,
which a published G1 journal replays exactly.

## Decision

**Comments stay beside the tree. `format_source(module, source)` reads them from the
source and weaves them back into the canonical form as it prints; `wyrd fmt` uses it.
Everything else renders the tree alone, exactly as before.**

- **Where they are.** The lexer reads no comment, so every `//` comment lies in a gap
  between two tokens, and a `//` inside a string is part of its token.
  `wyrd_syntax::comments(source)` lists them, each with its span and text, from those
  gaps.
- **Where they go.** The printer walks the tree in source order and stops before each
  item, each statement and tail, and each arm of a `match` or a `handle`, and at the end
  of each block and each list of arms. A comment is written at the first stop past it:
  - on its own line, at the indentation of what it precedes;
  - before the closing brace of the block it ends;
  - on the same line as the statement, item, or arm it follows on that line.
- **What moves.** A comment inside a declaration (a struct's field, an enum's case, a
  function's parameters) is written just before the declaration. One inside an
  expression with no stop of its own, such as a call's arguments split over lines, moves
  to the next stop. A function literal with a comment in its body stays a block, so the
  comment has a line.
- **What does not.** None is dropped, since the cursor only moves forward and whatever
  is left is written at the end. Their order is kept. At the top level a blank line
  after a comment is kept where the source had one, so a file's header stays parted from
  its `module` line.
- **What it is to everything else.** The tree is the same, so every hash is the same,
  and so is every diagnostic and repair. With no comments, `format_source` is exactly
  `format_module`. The weave travels in the printer's context as an option, so no global
  state is involved, and the printers that repairs and hashes use never see one.

## Alternatives considered

- **Comments in the tree, as trivia on its nodes.** That is what the outstanding note
  asked for. But every consumer of the tree would then have to skip them, and the hash
  and the repairs, which render the tree, would have to be taught not to print them. A
  comment beside the tree cannot leak into a hash, by construction.
- **Keeping each comment exactly where it was, inside expressions too.** That needs
  stops inside every expression and a rule for each, which means deciding how a
  call's arguments wrap. The canonical form does not wrap expressions yet. Moving such
  a comment to the next line keeps it, and its order.
- **Refusing to format a file with comments the printer cannot place.** That would make
  `fmt` useless on most real files.

## Consequences

- Every Wyrd program in the repository formats with every comment kept, in order, the
  same tree, and the same hash for each definition, and reformats to itself: 20
  programs and 270 comments, among them the G1 harness's 61 comment lines.
- No diagnostic changes: the sixth G1 journal still replays, and WyrdBench's 88
  diagnostics still each carry a repair.
- **What it is not.**
  - A comment inside an expression or a declaration moves to the nearest line the
    canonical form has. It is not kept at its column.
  - Blank lines inside a block are not kept; the canonical form has none there.
  - Only `//` comments exist. There is no block comment, and no doc comment the tree
    knows about.
  - `wyrd elaborate` and the text `wyrd admit` records render the tree alone, without
    comments. Admission itself splices source text, so the module it writes keeps its
    comments.

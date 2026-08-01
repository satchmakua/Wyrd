# PROGRESS — Wyrd + Weft

A build log of what shipped and the notable decisions behind it. **Keep it honest** —
this is the working memory between build sessions. The forward-looking plan and
acceptance tests live in [ROADMAP.md](ROADMAP.md); this is the backward-looking
"what got done and why" companion.

**Current phase:** Phase 0 — Kernel. **M0–M2 complete and verified.** Next: M3 —
types & effect inference (minimal).

## State of the tree

| Component | Where | Status |
|---|---|---|
| Content-addressed hashing | `crates/wyrd-store` | ✓ M0 — `ContentHash` (BLAKE3), hex/short/Display |
| Append-only content store | `crates/wyrd-store` (`store.rs`) | ✓ M2 — `Store`, hash-keyed, idempotent `put`, ordered |
| Lexer + tokens | `crates/wyrd-syntax` (`lexer.rs`, `token.rs`) | ✓ M0 — error-recovering, spans, keyword table |
| Structured diagnostics | `crates/wyrd-syntax/diagnostic.rs` | ✓ M0 — codes + spans + repairs (repair law) |
| Parser + AST | `crates/wyrd-syntax` (`parser.rs`, `ast.rs`) | ✓ M1 — recursive-descent + Pratt, recovery, depth guard |
| Canonical form (`fmt`) | `crates/wyrd-syntax/format.rs` | ✓ M2 — deterministic, idempotent, precedence-aware |
| Name-erasure + def hashing | `crates/wyrd-syntax/erase.rs` | ✓ M2 — local erasure, `definition_hash` |
| `wyrd` CLI | `crates/wyrd-cli` | ✓ M2 — +`fmt`/`defs`, `--json` faces |
| Types & effect inference | (new crate, M3) | ◻ M3 |
| One-shot handlers & interpreter | (new crate, M4) | ◻ M4 |
| Holes & WyrdBench v0 | cli + harness | ◻ M5 |

---

## M2 — Canonical form & content-addressed definitions  ·  built 2026-07-31  ·  ✓ verified

Delivered the "code as durable artifact" layer (§6.1, §6.2): a canonical formatter and
content-addressed, name-erased per-definition hashing, behind `wyrd fmt` and `wyrd defs`.

**What shipped:**

- **`format.rs`** — the canonical printer (`wyrd fmt`). Deterministic and **idempotent**
  because it round-trips: the output re-parses to the same tree. Expressions use
  **precedence-aware minimal parenthesization** (an output-precedence table mirroring
  the parser's `infix_op` binding powers); strings are **re-escaped** (the lexer decodes
  escapes, so the value must be re-encoded); declarations render inline when they fit a
  100-col budget, else one member per line; `match` arms are comma-joined so a reparse
  can't merge them.
- **`erase.rs`** — `erase_locals` + `definition_hash` = BLAKE3 of the erased canonical
  form. Erases **local value bindings only** (params, `let`/`var`) to De Bruijn-style
  placeholders; keeps the def's own name, field/variant/method names, free references,
  and — deliberately — `match` patterns.
- **`store.rs`** (in `wyrd-store`) — an append-only, hash-keyed `Store` with idempotent
  `put` and deterministic (ordered) iteration. `wyrd defs` ingests each definition and
  reports `store: N objects`, demonstrating content-addressed dedup.

**Two load-bearing soundness decisions (honesty requirement):**

1. **Patterns are not erased.** A bare pattern identifier (`Low`) is a binding *or* a
   nullary variant, undecidable without name resolution (M3). Erasing it could give two
   *distinct* programs the same hash — a collision is far worse than missing an
   alpha-rename — so patterns and their in-arm references are kept verbatim. Result: the
   hash is **sound** (distinct programs never collide) and invariant under local rename,
   which is exactly what M2 claims. Reference/def-name erasure (Unison-style, needs
   resolution) is deferred to M3+.
2. **Placeholders use a `#` prefix, not `_`.** `_0` is a legal source identifier, so
   `_N` placeholders would let a user's free `_0` collide with a generated one — making
   `fn f(a){g(a)}` and `fn f(a){g(_0)}` (two different programs) hash equal. `#` cannot
   begin an identifier, so placeholders can never coincide with source names. Caught by
   my own analysis while scoping the review; fixed with a regression test.

**How it was verified (concrete evidence):**

- `cargo test --all` → **60 passed, 0 failed** (was 39 at M1; +21 for M2: 12 canonical
  incl. a 24-construct round-trip/idempotence corpus, +3 store, +6 cli).
- `cargo clippy --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd fmt examples/forecast.wy` is idempotent; `wyrd defs` lists 5 stable hashes
  (uses excluded); local/param rename preserves a hash while a changed body/selector
  does not.

**Review status — a follow-up, stated plainly.** Unlike M1, the automated multi-agent
adversarial review did **not** complete for M2: the first run was lost when the process
exited, and the relaunch hit the subagent session limit. I substituted the round-trip
lens with a direct 24-construct property test and reasoned through the erasure-soundness
and store/CLI lenses manually (which is how the placeholder-collision bug was found).
**A full adversarial review of `format.rs`/`erase.rs` remains an open follow-up** for a
session with subagent budget — worth doing before these hashes are treated as stable
package identities.

**Gotchas for the next session:**

- `definition_hash` changed the placeholder scheme (`_N` → `#N`), so any hash recorded
  before this commit is stale. Hashes are not a compatibility surface yet.
- `format_item` on an erased AST is what gets hashed; it is *not* meant to be re-parsed
  (the `#N` placeholders aren't valid identifiers). Human `wyrd fmt` formats the
  original (un-erased) AST.
- M2 keeps the definition's own name in the hash, so `fn a`/`fn b` with identical bodies
  do **not** share a hash yet. That changes when name resolution lands.

---

## M1 — Parser → canonical AST  ·  built 2026-07-24  ·  ✓ verified

Added the second stage of the compiler pipeline (§16.2): tokens → module AST, behind
`wyrd parse <file> [--json]`.

**What shipped:**

- **`ast.rs`** — the AST for the module subset: `Module`/`Item` (use/struct/enum/
  trait/fn), `FnSig` with `uses`/`requires`/`ensures`, `Type` (named + generics +
  `&`/`&mut`), a Pratt `Expr` (literals, names, field/call/try postfix, unary/binary
  ops, lists, `match`), `Pattern`, `Stmt`, `Block`, and an `Expr::Error` recovery
  node. serde **internally tagged** (`"kind"`/`"body"`) for a clean, navigable
  `wyrd.parse.v0` JSON face.
- **`parser.rs`** — recursive descent for items/declarations + a Pratt loop for
  expressions (postfix binds tighter than any infix; precedence table in `infix_op`).
  **Error-recovering** end to end: `expect()` emits repair-carrying `W0100`; unknown
  items/expressions emit `W0101`; the item loop resynchronizes to the next
  item-start keyword; every loop is guaranteed to make progress.
- **`wyrd parse`** — human outline (module + one line per item) and `--json` tree,
  exit-code-on-diagnostics. Added `mut` keyword + `TokenKind::glyph()` (for
  "insert `X`" repairs) to `token.rs`.

**Newline-insensitivity, by design.** The lexer discards newlines, and the grammar
has no statement terminator — this works because Wyrd has no application-by-
juxtaposition, so `expr expr` always ends the first expression. An adversarial
reviewer flagged this as "statements silently merge"; an independent verifier
**refuted** it (it is the intended, correct parse). Recorded here so it isn't
re-litigated.

**Hardened via adversarial review.** Ran a 4-lens multi-agent review (precedence,
termination/recovery, grammar faithfulness, AST/serde), each finding
independently verified by a skeptic. Two lenses were clean. Two real defects found
and **fixed**:

1. **(high) Unbounded recursion → stack overflow.** The recursive-descent + Pratt
   parser had no depth guard; ~1000 nested `(`/`[`/`!`/`&` (or generic-type args)
   would abort the process with a stack overflow — a fatal, uncatchable crash that
   violates the "parser terminates on all inputs" invariant. **Fix:** a `MAX_DEPTH`
   (256) guard on `expr_bp`/`type_`/`pattern`; past it, `trip_depth()` emits one
   `W0102` and fast-forwards to EOF so the parser unwinds quietly. Regression test
   feeds 20,000-deep nesting of each cycle and asserts graceful termination.
2. **(low) Wrong statement span.** A non-tail expression statement's `Stmt::Expr.span`
   used `prev_span()` (last token only) instead of `join(start, prev_span())`.
   **Fix:** capture `stmt_start` before parsing. Regression test asserts the span
   covers the whole statement.

**How it was verified (concrete evidence):**

- `cargo test --all` → **39 passed, 0 failed** (was 21 at M0; +18 for M1: 12 parser
  integration + 2 hardening regression + parser support, +4 cli).
- `cargo clippy --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd parse --json examples/forecast.wy` → `forecast.core`, 7 items, 0 diagnostics,
  exit 0. Truncated file → `error[W0100]: expected }` + `repair: insert }`, exit 1.

**Gotchas for the next session:**

- **Name erasure is not done yet.** The AST preserves local names; M2 (canonical form
  + content-addressed definitions) is where renaming a local must stop changing a
  definition's hash (§6.2). Don't assume hash-stability across renames until then.
- `TokenKind::label()` and the internal serde tags are a **stable `--json` surface** —
  add, don't rename.
- The depth guard trades completeness past 256 nesting levels for stack safety; if a
  legitimate program ever hits it, raise `MAX_DEPTH` (it's one const) rather than
  removing the guard.

---

## M0 — Skeleton & it runs  ·  built 2026-07-24  ·  ✓ verified

Stood up the project from the foundational design (v0.2). It is a **Rust Cargo
workspace** — the stack the design mandates (§16.2) — split by component boundary
(see [ADR-0002](docs/adr/0002-rust-cargo-workspace.md)). M0 delivers the front of the
compiler pipeline (§16.2) end-to-end behind the agent-first `wyrd` CLI.

**What shipped:**

- **`wyrd-store`** — `ContentHash`, the content-addressed store primitive (BLAKE3 of
  canonical bytes), the root of "code as durable artifact" (§6.2). Full 64-char hex,
  `7f3a91…` short form for human output, ordered/hashable for use as a map key.
- **`wyrd-syntax`** — an **error-recovering** lexer over a real slice of the surface
  syntax (§9.9): keywords, identifiers, int/float/string literals with escapes,
  multi-char operators (`->`, `::`, `++`, `???` holes, `@` labels), `//` comments, and
  byte-offset spans. Diagnostics are **structured values first, prose second** (§6.3)
  with a versioned code registry (`W0001` unexpected char, `W0002` unterminated
  string) and — per the **repair law** — a machine-applicable repair on each.
- **`wyrd-cli`** — the `wyrd` binary: `version`, `hash <file>`, `tokens <file>`, each
  with a schema-tagged `--json` face (`wyrd.<cmd>.v0`), because the toolchain is an API
  for agents first (§16.5). Command logic lives in the library (testable); `main.rs`
  is a thin wrapper that maps error diagnostics to a non-zero exit code so an agent
  loop can branch on it.
- **`examples/forecast.wy`** — the canonical north-star program from §9.9, kept as the
  standing end-to-end fixture. It lexes with zero diagnostics.
- **Hygiene:** Apache-2.0 `LICENSE` + `NOTICE` (design §19.2 mandates Apache-2.0, not
  the template's MIT — the patent grant matters and the substrate must be
  vendor-neutral); `.gitignore`/`.gitattributes` (Cargo.lock committed for
  reproducible builds, §16.1); pinned `rust-toolchain.toml`; GitHub Actions CI
  (fmt + clippy `-D warnings` + test); `.claude/launch.json` for the `/run` skill.

**Key decisions:**

- **Workspace, not a single crate**, so components version and are reasoned about
  independently along the design's strata/service boundaries — but crates are added
  *per phase*, not scaffolded empty ahead of time.
- **`unsafe_code = "forbid"`** workspace-wide; FFI's later need for `unsafe` (§12) will
  go behind a dedicated wrapper crate that lifts the lint locally and carries declared
  obligations — a deliberate, auditable exception.
- **CLI logic in the library** returning strings, so it's unit- and integration-
  testable without spawning a process (the one integration test that *does* spawn the
  binary uses `CARGO_BIN_EXE_wyrd`, needing no extra dependency).
- Adopted the existing `docs/` foundational suite as the source of truth rather than
  duplicating 114 KB into `DESIGN.md`; `DESIGN.md` is a build-facing orientation that
  points into it by section.

**How it was verified (concrete evidence):**

- `cargo build --all` → clean.
- `cargo test --all` → **21 passed, 0 failed** (5 store + 9 lexer + 4 cli-lib +
  3 cli-integration).
- `cargo clippy --all-targets -- -D warnings` → clean (fixed `format_push_string` and
  `items_after_statements` during bring-up).
- `cargo fmt --all --check` → clean.
- Ran the binary: `wyrd version` prints version + phase; `wyrd hash
  examples/forecast.wy` → `d4b1c3…` (1135 bytes); `wyrd tokens examples/forecast.wy`
  → correct token stream with line:col; feeding `` ` `` yields `W0001` with a
  "remove this character" repair and **exit code 1**.

**Gotchas for the next session:**

- Integration tests reference the example via `concat!(env!("CARGO_MANIFEST_DIR"),
  "/../../examples/forecast.wy")` so they're cwd-independent — keep that path if the
  example moves.
- The lexer is intentionally permissive (recovery over rejection). M1's parser inherits
  the same stance: emit diagnostics with repairs and keep going, don't bail.
- `TokenKind::label()` strings are used in `--json` and tests — treat them as a stable
  surface; add new labels, don't rename existing ones.

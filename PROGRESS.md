# PROGRESS — Wyrd + Weft

A build log of what shipped and the notable decisions behind it. **Keep it honest** —
this is the working memory between build sessions. The forward-looking plan and
acceptance tests live in [ROADMAP.md](ROADMAP.md); this is the backward-looking
"what got done and why" companion.

**Current phase:** Phase 0 — Kernel. **M0 complete and verified.** Next: M1 — Parser →
canonical AST.

## State of the tree

| Component | Where | Status |
|---|---|---|
| Content-addressed hashing | `crates/wyrd-store` | ✓ M0 — `ContentHash` (BLAKE3), hex/short/Display |
| Lexer + tokens | `crates/wyrd-syntax` (`lexer.rs`, `token.rs`) | ✓ M0 — error-recovering, spans, keyword table |
| Structured diagnostics | `crates/wyrd-syntax/diagnostic.rs` | ✓ M0 — codes + spans + repairs (repair law) |
| `wyrd` CLI | `crates/wyrd-cli` | ✓ M0 — `version`/`hash`/`tokens`, `--json` faces |
| Parser / canonical AST | `crates/wyrd-syntax` | ◻ M1 |
| Content-addressed defs / `fmt` | `crates/wyrd-store` + syntax | ◻ M2 |
| Types & effect inference | (new crate, M3) | ◻ M3 |
| One-shot handlers & interpreter | (new crate, M4) | ◻ M4 |
| Holes & WyrdBench v0 | cli + harness | ◻ M5 |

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

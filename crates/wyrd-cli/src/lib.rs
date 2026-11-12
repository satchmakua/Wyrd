//! The `wyrd` toolchain — the agent-first CLI over the compiler front-end.
//!
//! > The toolchain is an API for agents first and a CLI for humans second, and is
//! > tested that way. (foundational design §16.5)
//!
//! Every subcommand therefore has a `--json` face with a stable, versioned schema
//! alongside its human rendering. Phase 0 exposes the commands the front-end,
//! checker, interpreter, and learnability harness can honestly back:
//!
//! - `wyrd tokens  <file>` — lex a `.wy` file to a token stream + diagnostics.
//! - `wyrd parse   <file>` — parse a `.wy` file to a module AST + diagnostics.
//! - `wyrd fmt     <file>` — render the one canonical form (§6.1).
//! - `wyrd defs    <file>` — list per-definition content hashes (§6.2).
//! - `wyrd holes   <file>` — open holes and the obligations a fill must meet (§6.6).
//! - `wyrd effects <file>` — the inferred/declared effect row per function (§9.3).
//! - `wyrd check   <file>` — every diagnostic, each with its repair (§6.3).
//! - `wyrd run     <file>` — run it; effects go to installed handlers (§9.3).
//! - `wyrd bench`          — `WyrdBench`: repair coverage and convergence (§7.1).
//! - `wyrd hash    <file>` — the content address of a source file.
//! - `wyrd version`        — toolchain identity and current phase.
//!
//! The command *logic* lives here as functions returning strings, so it is unit- and
//! integration-testable without spawning a process; `main.rs` is a thin wrapper that
//! does the file IO and printing.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use wyrd_check::check_module;
use wyrd_store::{ContentHash, Store};
use wyrd_syntax::ast::{FnBody, Item, Type};
use wyrd_syntax::{erase_locals, format_item, format_module, lex, parse, TokenKind};

/// The current build's version, from Cargo.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A one-line description of where the project is on the roadmap.
pub const PHASE: &str =
    "Phase 0 — Kernel (complete); Phase 1 — Authority (M6–M7.6 shipped; next: M8, operator grants and real I/O)";

/// `wyrd` — the language and runtime toolchain for machine-authored code.
#[derive(Parser, Debug)]
#[command(name = "wyrd", version = VERSION, about, long_about = None)]
pub struct Cli {
    /// Emit machine-readable JSON instead of human-facing text.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

/// The subcommands the walking skeleton supports.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Tokenize a `.wy` source file.
    Tokens {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Parse a `.wy` source file into a module AST.
    Parse {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Render a `.wy` file in canonical form (§6.1).
    Fmt {
        /// Path to a `.wy` file.
        file: String,
    },
    /// List each definition's content hash (§6.2).
    Defs {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Enumerate declared-but-unimplemented definitions and their obligations (§6.6).
    Holes {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Show each function's effect row, inferred or declared (§9.3).
    Effects {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Check a `.wy` file — syntax, names, effects, capabilities, and body rules —
    /// and report every diagnostic with its machine-applicable repair (§6.3).
    Check {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Run a `.wy` program (§9.3 — effects are answered by installed handlers).
    Run {
        /// Path to a `.wy` file.
        file: String,
        /// The function to call. Defaults to `main`.
        #[arg(long, default_value = "main")]
        entry: String,
        /// Seed for the default `random` handler, so runs are reproducible (§13.2).
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// The run's budget of evaluation steps. A run that uses it all is stopped
        /// with a diagnostic rather than left to spin.
        #[arg(long, default_value_t = DEFAULT_MAX_STEPS)]
        max_steps: u64,
    },
    /// Run `WyrdBench` and report repair coverage and convergence (§7.1, G9).
    Bench,
    /// Print the content hash (BLAKE3) of a source file.
    Hash {
        /// Path to a file.
        file: String,
    },
    /// Print version and phase information.
    Version,
}

/// Execute a parsed [`Cli`], returning the text to print and a process exit code.
///
/// The exit code is `1` when a command surfaces error-severity diagnostics (so an
/// agent loop can branch on it), and `0` otherwise.
///
/// # Errors
///
/// Returns an error if a referenced file cannot be read.
pub fn run(cli: &Cli) -> Result<(String, i32)> {
    match &cli.command {
        Command::Version => Ok((version_report(cli.json), 0)),
        Command::Hash { file } => {
            let bytes = std::fs::read(file).with_context(|| format!("reading {file}"))?;
            Ok((hash_report(file, &bytes, cli.json), 0))
        }
        Command::Tokens { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = tokens_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Parse { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = parse_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Fmt { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = fmt_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Defs { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = defs_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Run {
            file,
            entry,
            seed,
            max_steps,
        } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let options = RunOptions {
                entry,
                seed: *seed,
                max_steps: *max_steps,
            };
            let (report, failed) = run_report(file, &source, &options, cli.json);
            Ok((report, i32::from(failed)))
        }
        Command::Bench => Ok(bench_report(cli.json)),
        Command::Holes { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = holes_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Effects { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = effects_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
        Command::Check { file } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let (report, had_errors) = check_report(file, &source, cli.json);
            Ok((report, i32::from(had_errors)))
        }
    }
}

/// Check a file: every diagnostic the front-end and checker produce, in source order.
///
/// Parse errors are reported alone: checking a tree the parser had to patch around
/// would add diagnostics about code that is not really there.
///
/// Returns the report and whether any diagnostic was produced.
#[must_use]
pub fn check_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    if !parsed.has_errors() {
        diagnostics.extend(check_module(&parsed.module).diagnostics);
    }
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    let with_repair = diagnostics.iter().filter(|d| d.repair.is_some()).count();
    let failed = !diagnostics.is_empty();
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.check.v0",
            "file": path,
            "ok": !failed,
            "diagnostics": diagnostics,
            "with_repair": with_repair,
        });
        return (value.to_string(), failed);
    }
    if !failed {
        return (format!("{path}: ok, no diagnostics\n"), false);
    }
    let mut out = String::new();
    for diag in &diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    let _ = writeln!(
        out,
        "\n{path}: {} ({with_repair} with a machine-applicable repair)",
        count(diagnostics.len(), "diagnostic")
    );
    (out, true)
}

/// Render version/phase info.
#[must_use]
pub fn version_report(json: bool) -> String {
    if json {
        serde_json::json!({
            "schema": "wyrd.version.v0",
            "name": "wyrd",
            "version": VERSION,
            "phase": PHASE,
        })
        .to_string()
    } else {
        format!("wyrd {VERSION}\n{PHASE}")
    }
}

/// Render the content hash of some bytes read from `path`.
#[must_use]
pub fn hash_report(path: &str, bytes: &[u8], json: bool) -> String {
    let hash = ContentHash::of(bytes);
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path);
    if json {
        serde_json::json!({
            "schema": "wyrd.hash.v0",
            "file": path,
            "algorithm": "blake3",
            "hash": hash.to_hex(),
            "short": hash.short(),
            "bytes": bytes.len(),
        })
        .to_string()
    } else {
        format!(
            "{short}  {name}  ({n} bytes)\nblake3:{hash}",
            short = hash.short(),
            n = bytes.len(),
        )
    }
}

/// Render the token stream and diagnostics for `source`.
///
/// Returns the report and whether any error-severity diagnostic was produced.
#[must_use]
pub fn tokens_report(path: &str, source: &str, json: bool) -> (String, bool) {
    use std::fmt::Write as _;
    let lexed = lex(source);
    let had_errors = lexed.has_errors();

    if json {
        let tokens: Vec<_> = lexed
            .tokens
            .iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| {
                serde_json::json!({
                    "label": t.kind.label(),
                    "text": t.span.slice(source),
                    "span": { "start": t.span.start, "end": t.span.end },
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.tokens.v0",
            "file": path,
            "tokens": tokens,
            "diagnostics": lexed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for tok in &lexed.tokens {
        if tok.kind == TokenKind::Eof {
            continue;
        }
        let at = tok.span.locate(source);
        let text = tok.span.slice(source);
        let _ = writeln!(
            out,
            "{:>4}:{:<3} {:<12} {}",
            at.line,
            at.col,
            tok.kind.label(),
            text
        );
    }
    let token_count = lexed.tokens.len().saturating_sub(1); // exclude EOF
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(token_count, "token"),
        count(lexed.diagnostics.len(), "diagnostic")
    );
    for diag in &lexed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// Parse `source` into a module AST and render it (human outline or `--json` tree).
///
/// Returns the report and whether any diagnostic was produced.
#[must_use]
pub fn parse_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let had_errors = parsed.has_errors();

    if json {
        let value = serde_json::json!({
            "schema": "wyrd.parse.v0",
            "file": path,
            "module": parsed.module,
            "diagnostics": parsed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    let _ = writeln!(out, "module {}", parsed.module.name.dotted());
    for item in &parsed.module.items {
        let _ = writeln!(out, "  {}", outline_item(item));
    }
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(parsed.module.items.len(), "item"),
        count(parsed.diagnostics.len(), "diagnostic")
    );
    for diag in &parsed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// `2 fields`, `1 method` — count with a naively pluralized noun.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Render `source` in canonical form (§6.1).
///
/// On a clean parse the result is the canonical source (and `--json` reports whether
/// it differed from the input). If the file does not parse, canonicalizing it would
/// be lossy, so the diagnostics are reported instead and nothing is reformatted.
#[must_use]
pub fn fmt_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.fmt.v0",
                "file": path,
                "formatted": serde_json::Value::Null,
                "changed": false,
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not formatted — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    let formatted = format_module(&parsed.module);
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.fmt.v0",
            "file": path,
            "formatted": formatted,
            "changed": formatted != source,
            "diagnostics": [],
        });
        return (value.to_string(), false);
    }
    (formatted, false)
}

/// List each definition's content hash (§6.2), ingesting them into an append-only
/// store to demonstrate content-addressed deduplication.
#[must_use]
pub fn defs_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let had_errors = parsed.has_errors();

    let mut store = Store::new();
    let mut rows: Vec<(String, String, ContentHash)> = Vec::new();
    for item in parsed.module.items.iter().filter(|i| i.is_definition()) {
        let bytes = format_item(&erase_locals(item), 0);
        let hash = store.put(bytes.as_bytes());
        let name = item.name().unwrap_or("_").to_string();
        rows.push((item.kind().to_string(), name, hash));
    }

    if json {
        let definitions: Vec<_> = rows
            .iter()
            .map(|(kind, name, hash)| {
                serde_json::json!({
                    "kind": kind,
                    "name": name,
                    "hash": hash.to_hex(),
                    "short": hash.short(),
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.defs.v0",
            "file": path,
            "definitions": definitions,
            "store": { "objects": store.len() },
            "diagnostics": parsed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for (kind, name, hash) in &rows {
        let _ = writeln!(out, "{}  {kind} {name}", hash.short());
    }
    let _ = writeln!(
        out,
        "\n{}, store: {}",
        count(rows.len(), "definition"),
        count(store.len(), "object")
    );
    for diag in &parsed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// Enumerate the module's **holes** — declared-but-unimplemented definitions
/// (`= ???`) — with their obligations (§6.6).
///
/// This is the native surface for specification-first delegation: a planner writes
/// signatures, an implementing agent fills the holes, and the hole *is* the task
/// specification. Each entry carries what a fill must satisfy — the signature, the
/// effect row it may use, and the contract clauses it must maintain — so the bounds
/// are known *before* review rather than after.
#[must_use]
pub fn holes_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.holes.v0",
                "file": path,
                "holes": [],
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not analyzed — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    let checked = check_module(&parsed.module);
    let mut holes = Vec::new();
    for item in &parsed.module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        if !matches!(body, FnBody::Hole { .. }) {
            continue;
        }
        let row = checked
            .effects_of(&sig.name.text)
            .map(wyrd_check::EffectRow::to_vec)
            .unwrap_or_default();
        let at = sig.span.locate(source);
        holes.push((sig, row, at));
    }

    if json {
        let entries: Vec<_> = holes
            .iter()
            .map(|(sig, row, at)| {
                serde_json::json!({
                    "name": sig.name.text,
                    // The rendered signature is the specification a fill must meet.
                    "signature": format_item(
                        &Item::Fn {
                            sig: (*sig).clone(),
                            body: FnBody::Signature,
                            span: sig.span,
                        },
                        0,
                    ),
                    "effects": row,
                    "effects_declared": sig.is_effect_annotated(),
                    "requires": sig.requires.len(),
                    "ensures": sig.ensures.len(),
                    "line": at.line,
                    "column": at.col,
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.holes.v0",
            "file": path,
            "holes": entries,
            "diagnostics": checked.diagnostics,
        });
        return (value.to_string(), checked.has_errors());
    }

    let mut out = String::new();
    for (sig, row, at) in &holes {
        let _ = writeln!(out, "{}:{}  fn {}", at.line, at.col, sig.name.text);
        let effects = if row.is_empty() {
            "(none)".to_string()
        } else {
            row.join(", ")
        };
        let origin = if sig.is_effect_annotated() {
            "declared"
        } else {
            "inferred"
        };
        let _ = writeln!(out, "    effects: {effects}  ({origin})");
        if !sig.requires.is_empty() || !sig.ensures.is_empty() {
            let _ = writeln!(
                out,
                "    contracts: {} requires, {} ensures",
                sig.requires.len(),
                sig.ensures.len()
            );
        }
    }
    let _ = writeln!(out, "\n{}", count(holes.len(), "open hole"));
    for diag in &checked.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, checked.has_errors())
}

/// Run `WyrdBench` and report its two numbers (§7.1, §18 G9).
///
/// The exit code is `1` when repair coverage falls below the published floor, so the
/// gate fails a build rather than only printing a smaller number.
#[must_use]
pub fn bench_report(json: bool) -> (String, i32) {
    let report = wyrd_bench::run_bench();
    let failed = i32::from(!report.meets_floor());

    if json {
        let value = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
        return (value.to_string(), failed);
    }

    let mut out = String::new();
    for task in &report.tasks {
        let status = if task.converged { "ok  " } else { "FAIL" };
        let _ = writeln!(
            out,
            "{status}  {:<34} {:>2} diag  {:>2} round(s)  {}",
            task.name, task.initial_diagnostics, task.rounds, task.description
        );
    }
    let _ = writeln!(
        out,
        "
repair coverage:     {:.1}%  ({}/{} diagnostics carry a repair; floor {:.0}%)",
        report.repair_coverage * 100.0,
        report.diagnostics_with_repair,
        report.diagnostics_total,
        report.repair_coverage_floor * 100.0,
    );
    let _ = writeln!(
        out,
        "repair convergence:  {:.1}%  (broken tasks fixed by the compiler's own repairs)",
        report.repair_convergence * 100.0,
    );
    let _ = writeln!(
        out,
        "tasks converged:     {}/{}",
        report.converged, report.total
    );
    let _ = writeln!(
        out,
        "
measures: {}
does NOT measure: {}",
        report.measures, report.does_not_measure
    );
    if failed == 1 {
        let _ = writeln!(
            out,
            "
GATE FAILED: repair coverage is below the published floor."
        );
    }
    (out, failed)
}

/// Report each function's effect row — declared where annotated, inferred otherwise
/// (§9.3) — plus any resolver/checker diagnostics.
#[must_use]
pub fn effects_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    // Parse errors mean the tree is partial; report them rather than checking a
    // fragment and implying the rows are meaningful.
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.effects.v0",
                "file": path,
                "functions": [],
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not checked — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    let checked = check_module(&parsed.module);
    let had_errors = checked.has_errors();

    if json {
        let functions: Vec<_> = checked
            .functions
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "effects": f.row,
                    "source": f.source,
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.effects.v0",
            "file": path,
            "functions": functions,
            "diagnostics": checked.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for f in &checked.functions {
        let row = f.row.to_vec();
        let rendered = if row.is_empty() {
            "{}".to_string()
        } else {
            format!("{{ {} }}", row.join(", "))
        };
        let marker = match f.source {
            wyrd_check::EffectSource::Declared => "declared",
            wyrd_check::EffectSource::Inferred => "inferred",
        };
        let _ = writeln!(out, "fn {:<16} uses {rendered}  ({marker})", f.name);
    }
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(checked.functions.len(), "function"),
        count(checked.diagnostics.len(), "diagnostic")
    );
    for diag in &checked.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// The default step budget for `wyrd run`: the interpreter's own.
pub const DEFAULT_MAX_STEPS: u64 = wyrd_eval::DEFAULT_STEP_LIMIT;

/// How `wyrd run` runs a program.
#[derive(Clone, Copy, Debug)]
pub struct RunOptions<'a> {
    /// The function to call.
    pub entry: &'a str,
    /// Seed for the default `random` handler, so a run is reproducible (§13.2).
    pub seed: u64,
    /// The run's budget of evaluation steps.
    pub max_steps: u64,
}

/// Run a program: parse, **check**, then evaluate (§9.3).
///
/// Checking first is not a convenience — the interpreter's one-shot resumption is only
/// sound because `wyrd-check` has already rejected non-affine handler arms, so running
/// unchecked code would be running code whose reasoning no longer applies (§9.7).
///
/// Returns the report and whether the run failed.
#[must_use]
pub fn run_report(path: &str, source: &str, options: &RunOptions, json: bool) -> (String, bool) {
    let RunOptions {
        entry,
        seed,
        max_steps,
    } = *options;
    let parsed = parse(source);
    let checked = wyrd_check::check_module(&parsed.module);
    let mut diagnostics = parsed.diagnostics.clone();
    diagnostics.extend(checked.diagnostics.iter().cloned());

    if !diagnostics.is_empty() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.run.v0",
                "file": path,
                "entry": entry,
                "status": "rejected",
                "diagnostics": diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not run — the program was rejected:\n");
        for diag in &diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    // The entry point's row bounds the run: the interpreter refuses an ambient effect
    // outside it, so what `wyrd effects` reports is what the run may do.
    let effect_bound = checked
        .effects_of(entry)
        .map(|row| row.to_vec().into_iter().collect());
    let config = wyrd_eval::RunConfig {
        seed,
        step_limit: max_steps,
        effect_bound,
        ..wyrd_eval::RunConfig::default()
    };
    match wyrd_eval::run_module(&parsed.module, entry, config) {
        Ok(run) => {
            if json {
                let value = serde_json::json!({
                    "schema": "wyrd.run.v0",
                    "file": path,
                    "entry": entry,
                    "status": "ok",
                    "seed": seed,
                    "max_steps": max_steps,
                    "value": run.value,
                    "output": run.output,
                    "performances": run.performances,
                    "diagnostics": [],
                });
                return (value.to_string(), false);
            }
            let mut out = String::new();
            for line in &run.output {
                let _ = writeln!(out, "{line}");
            }
            let _ = writeln!(
                out,
                "\n{entry} -> {}  ({}, seed {seed})",
                run.value,
                count(
                    usize::try_from(run.performances).unwrap_or(usize::MAX),
                    "effect performance"
                ),
            );
            (out, false)
        }
        Err(err) => (
            runtime_error_report(path, source, options, &err, json),
            true,
        ),
    }
}

/// The report for a run that failed at runtime.
fn runtime_error_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    err: &wyrd_eval::RuntimeError,
    json: bool,
) -> String {
    let at = err.span.locate(source);
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.run.v0",
            "file": path,
            "entry": options.entry,
            "status": "error",
            "seed": options.seed,
            "max_steps": options.max_steps,
            "error": err.error.to_string(),
            "output": err.output,
            "line": at.line,
            "column": at.col,
            "diagnostics": [],
        });
        return value.to_string();
    }
    // Show what the program managed to emit before it failed: it really did print
    // those lines, and discarding them would misreport the run.
    let mut out = String::new();
    for line in &err.output {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(
        out,
        "\nruntime error: {}\n  --> {}:{}",
        err.error, at.line, at.col
    );
    if matches!(err.error, wyrd_eval::EvalError::StepLimit(_)) {
        let _ = writeln!(
            out,
            "  hint: a long run needs a larger budget (`--max-steps {}`); a loop that \
             never ends needs a fix",
            options.max_steps.saturating_mul(10)
        );
    }
    out
}

/// A one-line outline of a top-level item, for the `parse` command's readable view.
fn outline_item(item: &Item) -> String {
    match item {
        Item::Use { path, group, .. } => {
            if group.is_empty() {
                format!("use {}", path.dotted())
            } else {
                let names: Vec<_> = group.iter().map(|g| g.text.as_str()).collect();
                format!("use {} {{{}}}", path.dotted(), names.join(", "))
            }
        }
        Item::Struct { name, fields, .. } => {
            format!("struct {} ({})", name.text, count(fields.len(), "field"))
        }
        Item::Enum { name, variants, .. } => {
            format!("enum {} ({})", name.text, count(variants.len(), "variant"))
        }
        Item::Trait { name, methods, .. } => {
            format!("trait {} ({})", name.text, count(methods.len(), "method"))
        }
        Item::Capability {
            name, operations, ..
        } => format!(
            "capability {} ({})",
            name.text,
            count(operations.len(), "operation")
        ),
        Item::Fn { sig, body, .. } => {
            let mut line = format!("fn {}({})", sig.name.text, count(sig.params.len(), "param"));
            if let Some(ret) = &sig.ret {
                let _ = write!(line, " -> {}", type_head(ret));
            }
            if !sig.uses.is_empty() {
                let effects: Vec<_> = sig
                    .uses
                    .iter()
                    .map(wyrd_syntax::ast::Path::dotted)
                    .collect();
                let _ = write!(line, " uses {{{}}}", effects.join(", "));
            }
            if !sig.requires.is_empty() {
                let _ = write!(line, " requires {}", sig.requires.len());
            }
            match body {
                FnBody::Hole { .. } => line.push_str(" = ???"),
                FnBody::Signature => line.push_str(" (signature)"),
                FnBody::Block { .. } => {}
            }
            line
        }
    }
}

/// A short rendering of a type's head, for outlines.
fn type_head(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.dotted(),
        Type::Ref { mutable, inner, .. } => {
            let amp = if *mutable { "&mut " } else { "&" };
            format!("{amp}{}", type_head(inner))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_json_has_a_schema() {
        let v: serde_json::Value = serde_json::from_str(&version_report(true)).unwrap();
        assert_eq!(v["schema"], "wyrd.version.v0");
        assert_eq!(v["version"], VERSION);
    }

    #[test]
    fn hash_report_is_stable_and_matches_store() {
        let bytes = b"module forecast.core";
        let expected = ContentHash::of(bytes).to_hex();
        let v: serde_json::Value =
            serde_json::from_str(&hash_report("forecast.wy", bytes, true)).unwrap();
        assert_eq!(v["hash"], expected);
        assert_eq!(v["algorithm"], "blake3");
    }

    #[test]
    fn tokens_report_flags_errors() {
        let (_report, had_errors) = tokens_report("x.wy", "let x = `", false);
        assert!(had_errors, "unexpected char should set the error flag");

        let (_report, clean) = tokens_report("x.wy", "let x = 1", false);
        assert!(!clean, "valid input should not flag errors");
    }

    #[test]
    fn tokens_json_lists_labels() {
        let (report, _) = tokens_report("x.wy", "fn main", true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["tokens"][0]["label"], "fn");
        assert_eq!(v["tokens"][1]["text"], "main");
    }

    #[test]
    fn parse_json_has_module_and_schema() {
        let (report, had_errors) = parse_report("x.wy", "module a.b\nfn f() { x }", true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.parse.v0");
        assert_eq!(v["module"]["name"]["segments"][1]["text"], "b");
        assert_eq!(v["module"]["items"][0]["kind"], "fn");
    }

    #[test]
    fn parse_report_flags_missing_brace_with_a_code() {
        let (report, had_errors) = parse_report("x.wy", "module m\nstruct S { a: T ", false);
        assert!(had_errors);
        assert!(
            report.contains("W0100"),
            "should render the expected-token code"
        );
    }

    #[test]
    fn parse_outline_names_the_items() {
        let (report, _) = parse_report("x.wy", "module m\nstruct Site { a: T }", false);
        assert!(report.contains("module m"));
        assert!(report.contains("struct Site (1 field)"));
    }

    #[test]
    fn holes_json_lists_obligations() {
        let src = "module m
fn f(a: T) -> R uses { io.net } requires a.ok() = ???
fn g() { 1 }";
        let (report, _) = holes_report("x.wy", src, true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.holes.v0");
        let holes = v["holes"].as_array().unwrap();
        assert_eq!(holes.len(), 1, "only `f` is a hole; `g` has a body");
        assert_eq!(holes[0]["name"], "f");
        assert_eq!(holes[0]["effects"][0], "io.net");
        assert_eq!(holes[0]["requires"], 1);
        assert!(holes[0]["signature"]
            .as_str()
            .unwrap()
            .contains("fn f(a: T) -> R"));
    }

    #[test]
    fn holes_reports_none_for_a_fully_implemented_module() {
        let (report, _) = holes_report(
            "x.wy",
            "module m
fn f() { 1 }",
            true,
        );
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["holes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn bench_json_reports_coverage_above_the_floor() {
        let (report, code) = bench_report(true);
        assert_eq!(code, 0, "the gate should pass");
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.bench.v0");
        let coverage = v["repair_coverage"].as_f64().unwrap();
        let floor = v["repair_coverage_floor"].as_f64().unwrap();
        assert!(coverage >= floor, "coverage {coverage} below floor {floor}");
        // The artifact must disclaim the metric it does not produce.
        assert!(v["does_not_measure"].as_str().unwrap().contains("G1"));
    }

    #[test]
    fn fmt_is_idempotent() {
        let src = "module m\nfn   f ( )  {  g( 1 )  }";
        let (once, _) = fmt_report("x.wy", src, false);
        let (twice, _) = fmt_report("x.wy", &once, false);
        assert_eq!(once, twice, "fmt(fmt(x)) == fmt(x)");
    }

    #[test]
    fn fmt_refuses_to_format_broken_input() {
        let (report, had_errors) = fmt_report("x.wy", "module m\nstruct S { a: T ", true);
        assert!(had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert!(v["formatted"].is_null(), "must not emit lossy output");
    }

    #[test]
    fn defs_lists_definitions_but_not_uses() {
        let src = "module m\nuse std.io\nstruct S { a: T }\nfn f() { x }";
        let (report, had_errors) = defs_report("x.wy", src, true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.defs.v0");
        let defs = v["definitions"].as_array().unwrap();
        assert_eq!(defs.len(), 2, "the `use` is not a definition");
        assert_eq!(defs[0]["kind"], "struct");
        assert_eq!(v["store"]["objects"], 2);
    }

    #[test]
    fn effects_json_reports_rows_and_source() {
        let src = "module m\nfn net_op() uses { io.net } = ???\nfn caller() { net_op() }";
        let (report, had_errors) = effects_report("x.wy", src, true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.effects.v0");
        let fns = v["functions"].as_array().unwrap();
        assert_eq!(fns[0]["name"], "net_op");
        assert_eq!(fns[0]["source"], "declared");
        assert_eq!(fns[1]["name"], "caller");
        assert_eq!(fns[1]["source"], "inferred");
        assert_eq!(
            fns[1]["effects"][0], "io.net",
            "effects propagate to callers"
        );
    }

    #[test]
    fn effects_report_flags_a_row_violation_with_a_repair() {
        let src = "module m\nfn net_op() uses { io.net } = ???\nfn f() uses {} { net_op() }";
        let (report, had_errors) = effects_report("x.wy", src, true);
        assert!(had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        let diag = &v["diagnostics"][0];
        assert_eq!(diag["code"], "W0201");
        assert_eq!(diag["repair"]["replacement"], "uses { io.net }");
    }

    #[test]
    fn effects_refuses_to_check_broken_input() {
        let (report, had_errors) = effects_report("x.wy", "module m\nfn f( {", false);
        assert!(had_errors);
        assert!(report.contains("not checked"), "got: {report}");
    }

    #[test]
    fn defs_dedup_identical_definitions_in_the_store() {
        // Two definitions with the same erased canonical form share one store object,
        // even though both are listed. (M2 keeps the definition's own name, so this
        // needs matching names and bodies — a local rename would also dedup.)
        let src = "module m\nfn a() { g(1) }\nfn a() { g( 1 ) }";
        let (report, _) = defs_report("x.wy", src, true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["definitions"].as_array().unwrap().len(), 2);
        assert_eq!(v["store"]["objects"], 1, "identical content addresses once");
    }
}

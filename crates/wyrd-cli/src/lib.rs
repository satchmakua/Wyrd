//! The `wyrd` toolchain — the agent-first CLI over the compiler front-end.
//!
//! > The toolchain is an API for agents first and a CLI for humans second, and is
//! > tested that way. (foundational design §16.5)
//!
//! Every subcommand therefore has a `--json` face with a stable, versioned schema
//! alongside its human rendering. M0 exposes the three commands the walking
//! skeleton can honestly back:
//!
//! - `wyrd tokens <file>` — lex a `.wy` file to a token stream + diagnostics.
//! - `wyrd parse  <file>` — parse a `.wy` file to a module AST + diagnostics.
//! - `wyrd hash   <file>` — the content address of a source file (§6.2).
//! - `wyrd version`       — toolchain identity and current phase.
//!
//! The command *logic* lives here as functions returning strings, so it is unit- and
//! integration-testable without spawning a process; `main.rs` is a thin wrapper that
//! does the file IO and printing.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use wyrd_store::ContentHash;
use wyrd_syntax::ast::{FnBody, Item, Type};
use wyrd_syntax::{lex, parse, TokenKind};

/// The current build's version, from Cargo.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A one-line description of where the project is on the roadmap.
pub const PHASE: &str = "Phase 0 — Kernel (walking skeleton)";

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
    }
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

/// A one-line outline of a top-level item, for the human `parse` view.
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
}

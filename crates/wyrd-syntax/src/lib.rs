//! Wyrd surface syntax: lexer, tokens, and structured diagnostics.
//!
//! This crate is the front of the compiler pipeline (foundational design §16.2):
//!
//! ```text
//! source (.wy) → [lex] → tokens → [parse] → module AST → …
//!                ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
//!                this crate (M0: lex; M1: parse)
//! ```
//!
//! Canonical form, name resolution against the content-addressed store, and the
//! checkers arrive in later Phase-0 milestones. What ships now is the lexer, the
//! parser, and the diagnostic model everything upstream reuses.

pub mod ast;
pub mod diagnostic;
pub mod erase;
pub mod format;
pub mod lexer;
pub mod parser;
pub mod token;

pub use ast::Module;
pub use diagnostic::{Diagnostic, Repair, Severity};
pub use erase::{definition_hash, erase_locals};
// Re-exported so callers can name `definition_hash`'s return type without depending
// on `wyrd-store` directly.
pub use format::{format_item, format_module, format_source};
pub use lexer::{comments, lex, Comment, Lexed};
pub use parser::{parse, Parsed};
pub use token::{LineCol, Span, Token, TokenKind, KEYWORDS};
pub use wyrd_store::ContentHash;

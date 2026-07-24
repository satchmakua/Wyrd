//! Wyrd surface syntax: lexer, tokens, and structured diagnostics.
//!
//! This crate is the front of the compiler pipeline (foundational design §16.2):
//!
//! ```text
//! source (.wy) → [lex] → tokens → [parse] → canonical AST → …
//!                ^^^^^^^^^^^^^^^^
//!                this crate (M0)
//! ```
//!
//! The parser, canonical form, and name resolution against the content-addressed
//! store arrive in later Phase-0 milestones. What ships now is the lexer and the
//! diagnostic model everything upstream will reuse.

pub mod diagnostic;
pub mod lexer;
pub mod token;

pub use diagnostic::{Diagnostic, Repair, Severity};
pub use lexer::{lex, Lexed};
pub use token::{LineCol, Span, Token, TokenKind};

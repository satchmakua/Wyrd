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
pub mod lexer;
pub mod parser;
pub mod token;

pub use ast::Module;
pub use diagnostic::{Diagnostic, Repair, Severity};
pub use lexer::{lex, Lexed};
pub use parser::{parse, Parsed};
pub use token::{LineCol, Span, Token, TokenKind};

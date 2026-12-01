//! Tokens and source spans.
//!
//! Syntax is deliberately boring — the Rust/TypeScript/Python family surface of
//! foundational design §9.9 — because models transfer best onto mainstream syntax.
//! The novelty budget is spent on semantics, not on the grammar.

use serde::{Deserialize, Serialize};

/// A half-open byte range `[start, end)` into the source string.
///
/// Byte offsets (not line/column) are the primitive, because diagnostics reference
/// spans "by hash and offset" (§6.3); [`Span::locate`] derives a human line/column
/// only when rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// The first byte's offset.
    pub start: u32,
    /// The offset just past the last byte.
    pub end: u32,
}

impl Span {
    /// A span from byte offsets, held at `u32::MAX` past it.
    #[must_use]
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
        }
    }

    /// Its length in bytes.
    #[must_use]
    pub fn len(self) -> usize {
        (self.end - self.start) as usize
    }

    /// Whether it covers no bytes: an insertion point.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// The substring this span covers, or `""` if it is out of bounds.
    #[must_use]
    pub fn slice(self, source: &str) -> &str {
        source
            .get(self.start as usize..self.end as usize)
            .unwrap_or("")
    }

    /// 1-based line and column of the span's start, for human-facing rendering.
    #[must_use]
    pub fn locate(self, source: &str) -> LineCol {
        let mut line = 1u32;
        let mut col = 1u32;
        for (offset, ch) in source.char_indices() {
            if offset >= self.start as usize {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        LineCol { line, col }
    }
}

/// A 1-based line/column position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LineCol {
    /// The line, from 1.
    pub line: u32,
    /// The column, from 1.
    pub col: u32,
}

/// A lexical token: a classified [`TokenKind`] plus where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Token {
    /// What kind of token it is.
    pub kind: TokenKind,
    /// Where it is in the source.
    pub span: Span,
}

impl Token {
    /// A token of `kind` at `span`.
    #[must_use]
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// The kinds of token the lexer produces.
///
/// This is a slice of the surface language large enough to tokenize the canonical
/// example in `examples/forecast.wy`. It grows with the parser in later phases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TokenKind {
    // --- Literals and names ---
    /// An identifier or a type name.
    Ident(String),
    /// An integer literal, source text preserved (e.g. `100`, `1_000`).
    Int(String),
    /// A floating-point literal (e.g. `1.00`).
    Float(String),
    /// A string literal, with escapes resolved.
    Str(String),

    // --- Keywords ---
    /// `module`
    Module,
    /// `use`
    Use,
    /// `fn`
    Fn,
    /// `struct`
    Struct,
    /// `enum`
    Enum,
    /// `trait`
    Trait,
    /// `let`
    Let,
    /// `var`
    Var,
    /// `mut`
    Mut,
    /// `pub`
    Pub,
    /// `match`
    Match,
    /// `uses`
    Uses,
    /// `requires`
    Requires,
    /// `ensures`
    Ensures,
    /// `invariant`
    Invariant,
    /// `effect`
    Effect,
    /// `capability`
    Capability,
    /// `handle`
    Handle,
    /// `resume`
    Resume,
    /// `grant`
    Grant,
    /// `in`
    In,
    /// `as principal { … }`: the block runs as that principal (§9.5).
    As,
    /// `durable`
    Durable,
    /// `policy`
    Policy,
    /// `return`
    Return,
    /// `if`
    If,
    /// `else`
    Else,
    /// `while`
    While,
    /// `for`
    For,
    /// `break`
    Break,
    /// `continue`
    Continue,
    /// `unsafe`
    Unsafe,
    /// `true`
    True,
    /// `false`
    False,

    // --- Punctuation and operators ---
    /// `->` — return type, effect binding, and match arms (§9.9).
    Arrow,
    /// `::` — path separator.
    ColonColon,
    /// `++` — string concatenation (§9.9).
    PlusPlus,
    /// `???` — a hole: a declared-but-unimplemented body (§6.6).
    Hole,
    /// `@` — a label annotation, e.g. `name: String @ {internal}` (§9.9).
    At,
    /// `&&` — short-circuit logical and.
    AndAnd,
    /// `||` — short-circuit logical or.
    OrOr,
    /// `+=` — add-assign.
    PlusEq,
    /// `-=` — subtract-assign.
    MinusEq,
    /// `==`
    EqEq,
    /// `!=`
    NotEq,
    /// `<=`
    LtEq,
    /// `>=`
    GtEq,
    /// `=`
    Eq,
    /// `<`
    Lt,
    /// `>`
    Gt,
    /// `!`
    Bang,
    /// `?`
    Question,
    /// `&`
    Amp,
    /// `|`
    Pipe,
    /// `.`
    Dot,
    /// `,`
    Comma,
    /// `;`
    Semi,
    /// `:`
    Colon,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `[`
    LBracket,
    /// `]`
    RBracket,

    /// A byte the lexer could not classify. Recovery emitted a diagnostic and kept
    /// going, so tooling still sees the whole token stream.
    Error(char),

    /// End of input. Always the final token.
    Eof,
}

/// Every keyword, with the token it is: the table the lexer reads, and the words an
/// editor's grammar has to highlight (`editors/vscode`, held to this by a test).
pub const KEYWORDS: &[(&str, TokenKind)] = &[
    ("module", TokenKind::Module),
    ("use", TokenKind::Use),
    ("fn", TokenKind::Fn),
    ("struct", TokenKind::Struct),
    ("enum", TokenKind::Enum),
    ("trait", TokenKind::Trait),
    ("let", TokenKind::Let),
    ("var", TokenKind::Var),
    ("mut", TokenKind::Mut),
    ("pub", TokenKind::Pub),
    ("match", TokenKind::Match),
    ("uses", TokenKind::Uses),
    ("requires", TokenKind::Requires),
    ("ensures", TokenKind::Ensures),
    ("invariant", TokenKind::Invariant),
    ("effect", TokenKind::Effect),
    ("capability", TokenKind::Capability),
    ("handle", TokenKind::Handle),
    ("resume", TokenKind::Resume),
    ("grant", TokenKind::Grant),
    ("as", TokenKind::As),
    ("in", TokenKind::In),
    ("durable", TokenKind::Durable),
    ("policy", TokenKind::Policy),
    ("return", TokenKind::Return),
    ("if", TokenKind::If),
    ("else", TokenKind::Else),
    ("while", TokenKind::While),
    ("for", TokenKind::For),
    ("break", TokenKind::Break),
    ("continue", TokenKind::Continue),
    ("unsafe", TokenKind::Unsafe),
    ("true", TokenKind::True),
    ("false", TokenKind::False),
];

impl TokenKind {
    /// Classify an identifier-shaped lexeme as a keyword, or `None` if it is a
    /// plain identifier.
    #[must_use]
    pub fn keyword(lexeme: &str) -> Option<TokenKind> {
        KEYWORDS
            .iter()
            .find(|(word, _)| *word == lexeme)
            .map(|(_, kind)| kind.clone())
    }

    /// A short, stable label for this kind — used in `--json` output and tests.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            TokenKind::Ident(_) => "ident",
            TokenKind::Int(_) => "int",
            TokenKind::Float(_) => "float",
            TokenKind::Str(_) => "str",
            TokenKind::Module => "module",
            TokenKind::Use => "use",
            TokenKind::Fn => "fn",
            TokenKind::Struct => "struct",
            TokenKind::Enum => "enum",
            TokenKind::Trait => "trait",
            TokenKind::Let => "let",
            TokenKind::Var => "var",
            TokenKind::Mut => "mut",
            TokenKind::Pub => "pub",
            TokenKind::Match => "match",
            TokenKind::Uses => "uses",
            TokenKind::Requires => "requires",
            TokenKind::Ensures => "ensures",
            TokenKind::Invariant => "invariant",
            TokenKind::Effect => "effect",
            TokenKind::Capability => "capability",
            TokenKind::Handle => "handle",
            TokenKind::Resume => "resume",
            TokenKind::Grant => "grant",
            TokenKind::In => "in",
            TokenKind::As => "as",
            TokenKind::Durable => "durable",
            TokenKind::Policy => "policy",
            TokenKind::Return => "return",
            TokenKind::If => "if",
            TokenKind::Else => "else",
            TokenKind::While => "while",
            TokenKind::For => "for",
            TokenKind::Break => "break",
            TokenKind::Continue => "continue",
            TokenKind::Unsafe => "unsafe",
            TokenKind::True => "true",
            TokenKind::False => "false",
            TokenKind::Arrow => "arrow",
            TokenKind::ColonColon => "coloncolon",
            TokenKind::PlusPlus => "plusplus",
            TokenKind::Hole => "hole",
            TokenKind::At => "at",
            TokenKind::AndAnd => "and_and",
            TokenKind::OrOr => "or_or",
            TokenKind::PlusEq => "plus_eq",
            TokenKind::MinusEq => "minus_eq",
            TokenKind::EqEq => "eqeq",
            TokenKind::NotEq => "noteq",
            TokenKind::LtEq => "lteq",
            TokenKind::GtEq => "gteq",
            TokenKind::Eq => "eq",
            TokenKind::Lt => "lt",
            TokenKind::Gt => "gt",
            TokenKind::Bang => "bang",
            TokenKind::Question => "question",
            TokenKind::Amp => "amp",
            TokenKind::Pipe => "pipe",
            TokenKind::Dot => "dot",
            TokenKind::Comma => "comma",
            TokenKind::Semi => "semi",
            TokenKind::Colon => "colon",
            TokenKind::Plus => "plus",
            TokenKind::Minus => "minus",
            TokenKind::Star => "star",
            TokenKind::Slash => "slash",
            TokenKind::Percent => "percent",
            TokenKind::LParen => "lparen",
            TokenKind::RParen => "rparen",
            TokenKind::LBrace => "lbrace",
            TokenKind::RBrace => "rbrace",
            TokenKind::LBracket => "lbracket",
            TokenKind::RBracket => "rbracket",
            TokenKind::Error(_) => "error",
            TokenKind::Eof => "eof",
        }
    }

    /// Whether this token is a keyword.
    #[must_use]
    pub fn is_keyword(&self) -> bool {
        TokenKind::keyword(self.label()).is_some()
    }

    /// The canonical source text for a *fixed* token (keyword or punctuation), or
    /// `None` for tokens whose text varies (identifiers, literals, errors, EOF).
    ///
    /// Used to render "expected `}`" messages and to build "insert the missing
    /// token" repairs (the repair law, §6.3).
    #[must_use]
    pub fn glyph(&self) -> Option<&'static str> {
        let g = match self {
            TokenKind::Arrow => "->",
            TokenKind::ColonColon => "::",
            TokenKind::PlusPlus => "++",
            TokenKind::Hole => "???",
            TokenKind::At => "@",
            TokenKind::AndAnd => "&&",
            TokenKind::OrOr => "||",
            TokenKind::PlusEq => "+=",
            TokenKind::MinusEq => "-=",
            TokenKind::EqEq => "==",
            TokenKind::NotEq => "!=",
            TokenKind::LtEq => "<=",
            TokenKind::GtEq => ">=",
            TokenKind::Eq => "=",
            TokenKind::Lt => "<",
            TokenKind::Gt => ">",
            TokenKind::Bang => "!",
            TokenKind::Question => "?",
            TokenKind::Amp => "&",
            TokenKind::Pipe => "|",
            TokenKind::Dot => ".",
            TokenKind::Comma => ",",
            TokenKind::Semi => ";",
            TokenKind::Colon => ":",
            TokenKind::Plus => "+",
            TokenKind::Minus => "-",
            TokenKind::Star => "*",
            TokenKind::Slash => "/",
            TokenKind::Percent => "%",
            TokenKind::LParen => "(",
            TokenKind::RParen => ")",
            TokenKind::LBrace => "{",
            TokenKind::RBrace => "}",
            TokenKind::LBracket => "[",
            TokenKind::RBracket => "]",
            _ if self.is_keyword() => self.label(),
            _ => return None,
        };
        Some(g)
    }
}

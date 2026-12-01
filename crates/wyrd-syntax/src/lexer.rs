//! The lexer: source text → a stream of [`Token`]s, with structured diagnostics.
//!
//! The lexer *recovers*: on an unclassifiable byte or an unterminated string it
//! records a [`Diagnostic`] and keeps going, so tooling always sees the whole
//! token stream rather than stopping at the first mistake. That is the same
//! "compiler is the environment" stance that motivates the repair law (§6.3).

use crate::diagnostic::{codes, Diagnostic};
use crate::token::{Span, Token, TokenKind};

/// The result of lexing: the tokens (always ending in [`TokenKind::Eof`]) plus any
/// diagnostics gathered along the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lexed {
    /// The tokens, ending in [`TokenKind::Eof`].
    pub tokens: Vec<Token>,
    /// What went wrong, in source order.
    pub diagnostics: Vec<Diagnostic>,
}

impl Lexed {
    /// Whether any error-severity diagnostic was produced.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.diagnostics.is_empty()
    }
}

/// A `//` comment. The lexer reads none, so each lies in a gap between two tokens, and
/// the tree never holds one: no hash and no diagnostic can see a comment. `wyrd fmt`
/// weaves them back into the canonical form (`format::format_source`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    /// From the `//` to the end of its line, not including the line break.
    pub span: Span,
    /// The comment as written, `//` included, with trailing whitespace removed.
    pub text: String,
}

/// Every `//` comment in `source`, in order. A `//` inside a string literal is part of
/// a token, and only whitespace and comments lie between tokens, so each gap holds
/// exactly the comments there are.
#[must_use]
pub fn comments(source: &str) -> Vec<Comment> {
    let mut found = Vec::new();
    let mut from = 0usize;
    for token in lex(source).tokens {
        let to = (token.span.start as usize).min(source.len());
        comments_in(source, from, to, &mut found);
        from = from.max(token.span.end as usize);
    }
    comments_in(source, from, source.len(), &mut found);
    found
}

/// The comments in `source[from..to]`, a gap between tokens.
fn comments_in(source: &str, from: usize, to: usize, found: &mut Vec<Comment>) {
    let Some(gap) = source.get(from..to) else {
        return;
    };
    let mut offset = 0;
    while let Some(at) = gap[offset..].find("//") {
        let start = offset + at;
        let end = gap[start..].find('\n').map_or(gap.len(), |n| start + n);
        found.push(Comment {
            span: Span::new(from + start, from + end),
            text: gap[start..end].trim_end().to_string(),
        });
        offset = end;
    }
}

/// Tokenize `source`. Never fails: lexical problems surface as diagnostics.
#[must_use]
pub fn lex(source: &str) -> Lexed {
    Lexer::new(source).run()
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            tokens: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.tokens
            .push(Token::new(kind, Span::new(start, self.pos)));
    }

    fn run(mut self) -> Lexed {
        loop {
            self.skip_trivia();
            let start = self.pos;
            let Some(ch) = self.peek() else { break };

            // Multi-character operators, longest first.
            if self.eat("???") {
                self.push(TokenKind::Hole, start);
            } else if self.eat("->") {
                self.push(TokenKind::Arrow, start);
            } else if self.eat("::") {
                self.push(TokenKind::ColonColon, start);
            } else if self.eat("++") {
                self.push(TokenKind::PlusPlus, start);
            } else if self.eat("+=") {
                self.push(TokenKind::PlusEq, start);
            } else if self.eat("-=") {
                self.push(TokenKind::MinusEq, start);
            } else if self.eat("&&") {
                self.push(TokenKind::AndAnd, start);
            } else if self.eat("||") {
                self.push(TokenKind::OrOr, start);
            } else if self.eat("==") {
                self.push(TokenKind::EqEq, start);
            } else if self.eat("!=") {
                self.push(TokenKind::NotEq, start);
            } else if self.eat("<=") {
                self.push(TokenKind::LtEq, start);
            } else if self.eat(">=") {
                self.push(TokenKind::GtEq, start);
            } else if ch == '"' {
                self.lex_string(start);
            } else if ch.is_ascii_digit() {
                self.lex_number(start);
            } else if is_ident_start(ch) {
                self.lex_ident(start);
            } else if let Some(kind) = single_char(ch) {
                self.bump();
                self.push(kind, start);
            } else {
                // Unclassifiable byte: recover and report, with a repair.
                self.bump();
                let span = Span::new(start, self.pos);
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::UNEXPECTED_CHAR,
                        format!("unexpected character {ch:?}"),
                        span,
                    )
                    .with_repair("remove this character", span, ""),
                );
                self.push(TokenKind::Error(ch), start);
            }
        }

        self.tokens
            .push(Token::new(TokenKind::Eof, Span::new(self.pos, self.pos)));
        Lexed {
            tokens: self.tokens,
            diagnostics: self.diagnostics,
        }
    }

    /// Skip whitespace and `//` line comments. A comment is not a token; [`comments`]
    /// finds each one in the gaps this leaves between tokens.
    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('/') if self.rest().starts_with("//") => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                _ => break,
            }
        }
    }

    fn lex_ident(&mut self, start: usize) {
        while let Some(c) = self.peek() {
            if is_ident_continue(c) {
                self.bump();
            } else {
                break;
            }
        }
        let lexeme = &self.src[start..self.pos];
        let kind =
            TokenKind::keyword(lexeme).unwrap_or_else(|| TokenKind::Ident(lexeme.to_string()));
        self.push(kind, start);
    }

    fn lex_number(&mut self, start: usize) {
        self.eat_digits();
        // A `.` is part of the number only if a digit follows it — otherwise it is
        // field access, e.g. `100.per(Hour)`.
        let is_float = self.peek() == Some('.')
            && self
                .rest()
                .chars()
                .nth(1)
                .is_some_and(|c| c.is_ascii_digit());
        if is_float {
            self.bump(); // '.'
            self.eat_digits();
            self.push(
                TokenKind::Float(self.src[start..self.pos].to_string()),
                start,
            );
        } else {
            self.push(TokenKind::Int(self.src[start..self.pos].to_string()), start);
        }
    }

    fn eat_digits(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn lex_string(&mut self, start: usize) {
        self.bump(); // opening quote
        let mut value = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => {
                    // Unterminated. Where the line ends in closing delimiters the
                    // string never opened — `g("oops) }` — they are the code's, and
                    // the string ends before them: it is read so, and the rest lexed
                    // as code, so the one mistake is one diagnostic. Otherwise the
                    // string runs to the end of the line. The repair inserts the quote.
                    let raw = &self.src[start + 1..self.pos];
                    let keep = before_closers(raw);
                    if keep < raw.len() {
                        value = unescaped(&raw[..keep]);
                        self.pos = start + 1 + keep;
                    }
                    let span = Span::new(start, self.pos);
                    let point = Span::new(self.pos, self.pos);
                    self.diagnostics.push(
                        Diagnostic::error(
                            codes::UNTERMINATED_STRING,
                            "unterminated string literal",
                            span,
                        )
                        .with_repair("insert a closing '\"'", point, "\""),
                    );
                    self.push(TokenKind::Str(value), start);
                    return;
                }
                Some('"') => {
                    self.bump();
                    self.push(TokenKind::Str(value), start);
                    return;
                }
                Some('\\') => {
                    self.bump();
                    if let Some(escaped) = self.bump() {
                        value.push(escape(escaped));
                    }
                }
                Some(c) => {
                    self.bump();
                    value.push(c);
                }
            }
        }
    }
}

/// What `\c` stands for inside a string.
fn escape(c: char) -> char {
    match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '0' => '\0',
        other => other,
    }
}

/// The value of a string's raw text, its escapes read.
fn unescaped(raw: &str) -> String {
    let mut value = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(escaped) = chars.next() {
                value.push(escape(escaped));
            }
        } else {
            value.push(c);
        }
    }
    value
}

/// Where an unterminated string's text ends, if the rest of its line is closing
/// delimiters the string itself never opened (with spaces and commas among them): the
/// offset of the first of them. Otherwise the whole length.
fn before_closers(raw: &str) -> usize {
    // The closers with no opener before them in the text.
    let mut open = Vec::new();
    let mut unmatched = Vec::new();
    for (at, c) in raw.char_indices() {
        match c {
            '(' | '[' | '{' => open.push(c),
            ')' | ']' | '}' => {
                let opener = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if open.last() == Some(&opener) {
                    open.pop();
                } else {
                    unmatched.push(at);
                }
            }
            _ => {}
        }
    }
    let mut cut = raw.len();
    for (at, c) in raw.char_indices().rev() {
        if unmatched.contains(&at) {
            cut = at;
        } else if !(c.is_whitespace() || c == ',') {
            break;
        }
    }
    cut
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

fn single_char(c: char) -> Option<TokenKind> {
    let kind = match c {
        '@' => TokenKind::At,
        '=' => TokenKind::Eq,
        '<' => TokenKind::Lt,
        '>' => TokenKind::Gt,
        '!' => TokenKind::Bang,
        '?' => TokenKind::Question,
        '&' => TokenKind::Amp,
        '|' => TokenKind::Pipe,
        '.' => TokenKind::Dot,
        ',' => TokenKind::Comma,
        ';' => TokenKind::Semi,
        ':' => TokenKind::Colon,
        '+' => TokenKind::Plus,
        '-' => TokenKind::Minus,
        '*' => TokenKind::Star,
        '/' => TokenKind::Slash,
        '%' => TokenKind::Percent,
        '(' => TokenKind::LParen,
        ')' => TokenKind::RParen,
        '{' => TokenKind::LBrace,
        '}' => TokenKind::RBrace,
        '[' => TokenKind::LBracket,
        ']' => TokenKind::RBracket,
        _ => return None,
    };
    Some(kind)
}

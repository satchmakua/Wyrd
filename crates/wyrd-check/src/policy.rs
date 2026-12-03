//! Policy (M29, ADR-0034, §11.4): rules a run is held to, stated once by whoever deploys
//! the code, in a file of its own beside the grants.
//!
//! A policy file holds named policies, each a list of rules of four kinds:
//!
//! - `deny effect <effect> [when <condition>]`: the run may not perform the effect while
//!   the condition holds;
//! - `require <condition> [when <condition>]`: the run's grants and principal meet the
//!   condition, when the second holds;
//! - `deny admit when <condition>`: an admission is refused when it holds;
//! - `deny flow [{labels}] [to <sink>] [except [<places>]] [when <condition>]`: data
//!   carrying one of the labels may not be sent to a sink of that kind, but for the
//!   places excepted, while the condition holds (M34, ADR-0043; the `flow` module).
//!
//! A condition compares one of [`FACTS`], a fixed table, with a literal, so whether a
//! policy holds is decidable by construction (§2.2). This module reads and checks
//! policies and says what they refuse. The facts are the caller's: a run's grants and
//! principal, or an admission's report. It performs no I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::{lex, ContentHash, Span, Token, TokenKind};

use crate::names::closest;
use crate::prelude;

mod flow;

pub use flow::{FlowRefusal, FlowRule, HeldFlow};

/// What a policy's hash is taken over, before its canonical text: the version of the
/// rule language the hash was made under.
pub const SCHEMA: &str = "wyrd.policy.v0";

/// Billionths in one: a number in a policy is exact to the billionth (dollars, to the
/// nanodollar, as a run's budgets are kept).
const BILLION: u128 = 1_000_000_000;

/// How a fact may be compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    /// A word, compared with `==` or `!=`.
    Text,
    /// A whole number, always known.
    Count,
    /// A budget: a whole number, or unbounded where none was set.
    Limit,
    /// Dollars, exact to the billionth, or unbounded.
    Dollars,
    /// A set of names, or every name: `within` and `contains`.
    Set,
    /// A set of hosts: a listed host covers every port of it, as a grant does.
    Hosts,
    /// A set of paths: a listed path covers every path beneath it.
    Paths,
}

impl Shape {
    fn is_number(self) -> bool {
        matches!(self, Shape::Count | Shape::Limit | Shape::Dollars)
    }

    fn is_set(self) -> bool {
        matches!(self, Shape::Set | Shape::Hosts | Shape::Paths)
    }
}

/// When a fact is known: before a run, or at an admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Known {
    /// Before a run: from its grants and principal.
    Run,
    /// At an admission: from its report.
    Admission,
}

/// A fact a policy can ask about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct FactSpec {
    /// The fact's name, as a policy writes it: `model.usd`.
    pub name: &'static str,
    /// How it may be compared.
    pub shape: Shape,
    /// When it is known.
    pub known: Known,
    /// What it is, in a line.
    pub summary: &'static str,
}

/// Every fact a policy can ask about: the vocabulary, as data.
pub const FACTS: &[FactSpec] = &[
    FactSpec {
        name: "principal.kind",
        shape: Shape::Text,
        known: Known::Run,
        summary: "what the acting principal is: `human`, `service`, `agent`, or `model`",
    },
    FactSpec {
        name: "principal.depth",
        shape: Shape::Count,
        known: Known::Run,
        summary: "how many links the acting principal's chain has",
    },
    FactSpec {
        name: "principal.chain",
        shape: Shape::Set,
        known: Known::Run,
        summary: "the links of the acting principal's chain, each `kind:name`",
    },
    FactSpec {
        name: "net.hosts",
        shape: Shape::Hosts,
        known: Known::Run,
        summary: "the hosts the run may reach (every host for `net=*`)",
    },
    FactSpec {
        name: "net.methods",
        shape: Shape::Set,
        known: Known::Run,
        summary: "the HTTP methods the granted `Net` may use (every one, unless narrowed)",
    },
    FactSpec {
        name: "net.requests",
        shape: Shape::Limit,
        known: Known::Run,
        summary: "the most requests the granted `Net` may make",
    },
    FactSpec {
        name: "fs.read",
        shape: Shape::Paths,
        known: Known::Run,
        summary: "the paths the run may read beneath",
    },
    FactSpec {
        name: "fs.write",
        shape: Shape::Paths,
        known: Known::Run,
        summary: "the paths the run may write beneath",
    },
    FactSpec {
        name: "model.ids",
        shape: Shape::Set,
        known: Known::Run,
        summary: "the models the run may call, each `provider/id`",
    },
    FactSpec {
        name: "model.calls",
        shape: Shape::Limit,
        known: Known::Run,
        summary: "the most calls the granted `Model` may make",
    },
    FactSpec {
        name: "model.tokens",
        shape: Shape::Limit,
        known: Known::Run,
        summary: "the most tokens the granted `Model` may spend",
    },
    FactSpec {
        name: "model.usd",
        shape: Shape::Dollars,
        known: Known::Run,
        summary: "the most dollars the granted `Model` may spend",
    },
    FactSpec {
        name: "declassify.labels",
        shape: Shape::Set,
        known: Known::Run,
        summary:
            "the labels the granted `Declassify` may take off values (none, when none is granted)",
    },
    FactSpec {
        name: "contracts.failed",
        shape: Shape::Count,
        known: Known::Admission,
        summary: "functions whose contract failed its property tests",
    },
    FactSpec {
        name: "contracts.held",
        shape: Shape::Count,
        known: Known::Admission,
        summary: "functions whose contract held at every case tested",
    },
    FactSpec {
        name: "contracts.untested",
        shape: Shape::Count,
        known: Known::Admission,
        summary: "functions with a contract the property tests could not run",
    },
    FactSpec {
        name: "holes",
        shape: Shape::Count,
        known: Known::Admission,
        summary: "definitions declared `= ???`, not yet written",
    },
    FactSpec {
        name: "author.kind",
        shape: Shape::Text,
        known: Known::Admission,
        summary: "what the author is: `human`, `service`, `agent`, or `model`",
    },
    FactSpec {
        name: "author.chain",
        shape: Shape::Set,
        known: Known::Admission,
        summary: "the links of the author's chain, each `kind:name`",
    },
];

/// The fact named `name`, if a policy can ask about it.
#[must_use]
pub fn fact(name: &str) -> Option<&'static FactSpec> {
    FACTS.iter().find(|fact| fact.name == name)
}

/// Every effect a policy can name: those the prelude's operations perform.
#[must_use]
pub fn effects() -> BTreeSet<&'static str> {
    prelude::OPERATIONS
        .iter()
        .map(|operation| operation.effect)
        .chain(
            prelude::CAPABILITIES
                .iter()
                .flat_map(|capability| capability.operations.iter().map(|op| op.effect)),
        )
        .collect()
}

/// A fact's value, as the caller states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fact {
    /// A word.
    Text(String),
    /// A whole number.
    Count(u64),
    /// A budget, or dollars in billionths: `None` is unbounded.
    Limit(Option<u64>),
    /// A set: `None` is every member.
    Set(Option<BTreeSet<String>>),
}

/// The facts a rule is decided on, by name.
pub type Facts = BTreeMap<&'static str, Fact>;

/// A name as written, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// The name.
    pub text: String,
    /// Where it is written.
    pub span: Span,
}

/// One policy: its name and its rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    /// The policy's name.
    pub name: Named,
    /// Its rules, in the order written.
    pub rules: Vec<Rule>,
}

/// One rule, and when it applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// What the rule does.
    pub what: What,
    /// When it applies; `None` is always.
    pub when: Option<Condition>,
}

/// What a rule does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// `deny effect <effect>`: the run may not perform the effect.
    DenyEffect(Named),
    /// `require <condition>`: the run's grants and principal meet the condition.
    Require(Condition),
    /// `deny admit`: an admission is refused.
    DenyAdmit,
    /// `deny flow`: data carrying a label may not be sent to a sink (M34).
    DenyFlow(FlowRule),
}

/// A condition over facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    /// `a && b`: both hold.
    And(Box<Condition>, Box<Condition>),
    /// `a || b`: either holds.
    Or(Box<Condition>, Box<Condition>),
    /// `!a`: it does not hold.
    Not(Box<Condition>),
    /// `<fact> <op> <literal>`: a fact compared with a literal.
    Compare {
        /// The fact.
        fact: Named,
        /// The comparison.
        op: Op,
        /// The literal.
        value: Literal,
        /// Where the literal is written.
        value_span: Span,
    },
    /// `<fact> within [...]`: every member of a set fact is in the list.
    Within {
        /// The fact, a set.
        fact: Named,
        /// The members allowed.
        list: BTreeSet<String>,
        /// Where the list is written.
        list_span: Span,
    },
    /// `<fact> contains <word>`: a set fact holds the word.
    Contains {
        /// The fact, a set.
        fact: Named,
        /// The member it must hold.
        value: String,
        /// Where the member is written.
        value_span: Span,
    },
}

/// A comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `==`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
}

impl Op {
    fn text(self) -> &'static str {
        match self {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        }
    }
}

/// A literal a fact is compared with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Literal {
    /// A word, in quotes.
    Text(String),
    /// A number in billionths: `5` is 5,000,000,000 and `0.25` is 250,000,000.
    Number(u128),
}

// --- Reading -------------------------------------------------------------------

/// A policy file, read: its policies, and what is wrong with it.
#[derive(Debug)]
pub struct Read {
    /// The policies, in the order written.
    pub policies: Vec<Policy>,
    /// What is wrong with the file.
    pub diagnostics: Vec<Diagnostic>,
}

/// Read and check a policy file's text.
#[must_use]
pub fn read(text: &str) -> Read {
    let lexed = lex(text);
    let mut parser = Parser {
        tokens: &lexed.tokens,
        at: 0,
        diagnostics: lexed.diagnostics.clone(),
    };
    let policies = parser.file();
    let mut diagnostics = parser.diagnostics;
    let mut seen = BTreeSet::new();
    for policy in &policies {
        if !seen.insert(policy.name.text.clone()) {
            diagnostics.push(Diagnostic::error(
                codes::POLICY_MALFORMED,
                format!(
                    "a second policy named `{}`: each needs its own name",
                    policy.name.text
                ),
                policy.name.span,
            ));
        }
        for rule in &policy.rules {
            check_rule(rule, &mut diagnostics);
        }
    }
    Read {
        policies,
        diagnostics,
    }
}

struct Parser<'t> {
    tokens: &'t [Token],
    at: usize,
    diagnostics: Vec<Diagnostic>,
}

impl Parser<'_> {
    fn peek(&self) -> &TokenKind {
        self.tokens
            .get(self.at)
            .map_or(&TokenKind::Eof, |token| &token.kind)
    }

    fn span(&self) -> Span {
        self.tokens
            .get(self.at)
            .or_else(|| self.tokens.last())
            .map_or(Span::new(0, 0), |token| token.span)
    }

    fn bump(&mut self) -> Option<&Token> {
        let token = self.tokens.get(self.at)?;
        if token.kind != TokenKind::Eof {
            self.at += 1;
        }
        Some(token)
    }

    fn at_word(&self, word: &str) -> bool {
        matches!(self.peek(), TokenKind::Ident(text) if text == word)
    }

    fn malformed(&mut self, message: impl Into<String>) {
        let span = self.span();
        self.diagnostics
            .push(Diagnostic::error(codes::POLICY_MALFORMED, message, span));
    }

    /// Skip to the next token where a policy or a rule can start, or the end of a
    /// policy: what a malformed rule is recovered from.
    fn recover(&mut self) {
        while !matches!(
            self.peek(),
            TokenKind::Eof | TokenKind::Policy | TokenKind::RBrace
        ) && !self.at_word("deny")
            && !self.at_word("require")
        {
            self.at += 1;
        }
    }

    fn file(&mut self) -> Vec<Policy> {
        let mut policies = Vec::new();
        while *self.peek() != TokenKind::Eof {
            if *self.peek() != TokenKind::Policy {
                self.malformed("a policy file holds policies, each `policy Name { … }`");
                self.at += 1;
                while !matches!(self.peek(), TokenKind::Eof | TokenKind::Policy) {
                    self.at += 1;
                }
                continue;
            }
            self.bump();
            if let Some(policy) = self.policy() {
                policies.push(policy);
            }
        }
        policies
    }

    fn policy(&mut self) -> Option<Policy> {
        let TokenKind::Ident(name) = self.peek().clone() else {
            self.malformed("a policy needs a name: `policy Name { … }`");
            self.recover();
            return None;
        };
        let name = Named {
            text: name,
            span: self.span(),
        };
        self.bump();
        if *self.peek() != TokenKind::LBrace {
            self.malformed(format!("`policy {}` is followed by `{{`", name.text));
            self.recover();
            return None;
        }
        self.bump();
        let mut rules = Vec::new();
        loop {
            match self.peek() {
                TokenKind::RBrace => {
                    self.bump();
                    break;
                }
                TokenKind::Eof | TokenKind::Policy => {
                    self.malformed(format!("policy `{}` is not closed with `}}`", name.text));
                    break;
                }
                _ => match self.rule() {
                    Some(rule) => rules.push(rule),
                    None => self.recover(),
                },
            }
        }
        Some(Policy { name, rules })
    }

    fn rule(&mut self) -> Option<Rule> {
        let what = if self.at_word("deny") {
            self.bump();
            if *self.peek() == TokenKind::Effect {
                self.bump();
                What::DenyEffect(self.dotted("an effect, such as `io.net`")?)
            } else if self.at_word("admit") {
                self.bump();
                What::DenyAdmit
            } else if self.at_word("flow") {
                self.bump();
                What::DenyFlow(self.flow()?)
            } else {
                self.malformed(
                    "`deny` is followed by `effect <effect>`, `flow …`, or `admit when …`",
                );
                return None;
            }
        } else if self.at_word("require") {
            self.bump();
            What::Require(self.condition()?)
        } else {
            self.malformed("a rule starts with `deny` or `require`");
            return None;
        };
        let when = if self.at_word("when") {
            self.bump();
            Some(self.condition()?)
        } else {
            None
        };
        if what == What::DenyAdmit && when.is_none() {
            self.malformed("`deny admit` needs `when` and the condition it refuses on");
            return None;
        }
        Some(Rule { what, when })
    }

    /// `a.b.c`, as one name.
    fn dotted(&mut self, wanted: &str) -> Option<Named> {
        let TokenKind::Ident(first) = self.peek().clone() else {
            self.malformed(format!("expected {wanted}"));
            return None;
        };
        let start = self.span();
        let mut end = start;
        let mut text = first;
        self.bump();
        while *self.peek() == TokenKind::Dot {
            let next = self.tokens.get(self.at + 1).map(|token| token.kind.clone());
            let Some(TokenKind::Ident(part)) = next else {
                break;
            };
            self.bump();
            end = self.span();
            self.bump();
            text.push('.');
            text.push_str(&part);
        }
        Some(Named {
            text,
            span: Span::new(start.start as usize, end.end as usize),
        })
    }

    fn condition(&mut self) -> Option<Condition> {
        let mut left = self.both()?;
        while *self.peek() == TokenKind::OrOr {
            self.bump();
            let right = self.both()?;
            left = Condition::Or(Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn both(&mut self) -> Option<Condition> {
        let mut left = self.unary()?;
        while *self.peek() == TokenKind::AndAnd {
            self.bump();
            let right = self.unary()?;
            left = Condition::And(Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<Condition> {
        match self.peek() {
            TokenKind::Bang => {
                self.bump();
                Some(Condition::Not(Box::new(self.unary()?)))
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.condition()?;
                if *self.peek() != TokenKind::RParen {
                    self.malformed("expected `)`");
                    return None;
                }
                self.bump();
                Some(inner)
            }
            _ => self.test(),
        }
    }

    fn test(&mut self) -> Option<Condition> {
        let fact = self.dotted("a fact, such as `principal.kind`")?;
        let op = match self.peek() {
            TokenKind::EqEq => Op::Eq,
            TokenKind::NotEq => Op::Ne,
            TokenKind::Lt => Op::Lt,
            TokenKind::LtEq => Op::Le,
            TokenKind::Gt => Op::Gt,
            TokenKind::GtEq => Op::Ge,
            _ if self.at_word("within") => {
                self.bump();
                let (list, list_span) = self.list()?;
                return Some(Condition::Within {
                    fact,
                    list,
                    list_span,
                });
            }
            _ if self.at_word("contains") => {
                self.bump();
                let value_span = self.span();
                let TokenKind::Str(value) = self.peek().clone() else {
                    self.malformed("`contains` is followed by a string: `contains \"…\"`");
                    return None;
                };
                self.bump();
                return Some(Condition::Contains {
                    fact,
                    value,
                    value_span,
                });
            }
            _ => {
                self.malformed(format!(
                    "`{}` is compared with `==`, `!=`, `<`, `<=`, `>`, `>=`, `within`, or `contains`",
                    fact.text
                ));
                return None;
            }
        };
        self.bump();
        let value_span = self.span();
        let value = match self.peek().clone() {
            TokenKind::Str(text) => Literal::Text(text),
            TokenKind::Int(text) | TokenKind::Float(text) => {
                let Some(number) = billionths(&text) else {
                    self.malformed(format!(
                        "`{text}` is not a number a policy can hold: whole, or decimal to the billionth"
                    ));
                    return None;
                };
                Literal::Number(number)
            }
            _ => {
                self.malformed("a comparison is with a string or a number");
                return None;
            }
        };
        self.bump();
        Some(Condition::Compare {
            fact,
            op,
            value,
            value_span,
        })
    }

    /// `["a", "b"]`.
    fn list(&mut self) -> Option<(BTreeSet<String>, Span)> {
        let start = self.span();
        if *self.peek() != TokenKind::LBracket {
            self.malformed("`within` is followed by a list: `within [\"…\", \"…\"]`");
            return None;
        }
        self.bump();
        let mut list = BTreeSet::new();
        loop {
            match self.peek().clone() {
                TokenKind::RBracket => {
                    let end = self.span();
                    self.bump();
                    return Some((list, Span::new(start.start as usize, end.end as usize)));
                }
                TokenKind::Str(text) => {
                    self.bump();
                    list.insert(text);
                    match self.peek() {
                        TokenKind::Comma => {
                            self.bump();
                        }
                        TokenKind::RBracket => {}
                        _ => {
                            self.malformed("the strings of a list are separated by `,`");
                            return None;
                        }
                    }
                }
                _ => {
                    self.malformed("a list holds strings: `[\"…\", \"…\"]`");
                    return None;
                }
            }
        }
    }
}

/// A number as written, in billionths: whole, or decimal to the ninth place.
fn billionths(written: &str) -> Option<u128> {
    let written = written.replace('_', "");
    let (whole, fraction) = written.split_once('.').unwrap_or((&written, ""));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || fraction.len() > 9 || !(fraction.is_empty() || digits(fraction)) {
        return None;
    }
    let part = format!("{fraction:0<9}").parse::<u128>().ok()?;
    whole
        .parse::<u128>()
        .ok()?
        .checked_mul(BILLION)?
        .checked_add(part)
}

// --- Checking ------------------------------------------------------------------

/// What a rule may ask about: run facts for `deny effect`, `require`, and `deny flow`,
/// admission facts for `deny admit`.
fn check_rule(rule: &Rule, out: &mut Vec<Diagnostic>) {
    let known = match &rule.what {
        What::DenyEffect(effect) => {
            let effects = effects();
            if !effects.contains(effect.text.as_str()) {
                let message = format!("`{}` is not an effect a run can perform", effect.text);
                let diagnostic = Diagnostic::error(codes::POLICY_MALFORMED, message, effect.span);
                out.push(match closest(&effect.text, effects.iter().copied()) {
                    Some(near) => {
                        diagnostic.with_repair(format!("name `{near}`"), effect.span, near)
                    }
                    None => diagnostic,
                });
            }
            Known::Run
        }
        What::Require(condition) => {
            check_condition(condition, Known::Run, out);
            Known::Run
        }
        What::DenyAdmit => Known::Admission,
        // Its labels, its kind of sink, and its places are checked as they are read.
        What::DenyFlow(_) => Known::Run,
    };
    if let Some(when) = &rule.when {
        check_condition(when, known, out);
    }
}

fn check_condition(condition: &Condition, known: Known, out: &mut Vec<Diagnostic>) {
    match condition {
        Condition::And(a, b) | Condition::Or(a, b) => {
            check_condition(a, known, out);
            check_condition(b, known, out);
        }
        Condition::Not(inner) => check_condition(inner, known, out),
        Condition::Compare {
            fact,
            op,
            value,
            value_span,
        } => {
            let Some(spec) = spec_of(fact, known, out) else {
                return;
            };
            check_compare(spec, fact, *op, value, *value_span, out);
        }
        Condition::Within {
            fact,
            list_span,
            list,
            ..
        } => {
            let Some(spec) = spec_of(fact, known, out) else {
                return;
            };
            if !spec.shape.is_set() {
                let message = format!(
                    "`{}` is not a set: `within` asks whether a set's members are listed",
                    fact.text
                );
                let diagnostic = Diagnostic::error(codes::POLICY_MALFORMED, message, *list_span);
                out.push(match (spec.shape, list.iter().next()) {
                    (Shape::Text, Some(only)) if list.len() == 1 => {
                        let span = Span::new(fact.span.start as usize, list_span.end as usize);
                        diagnostic.with_repair(
                            format!("compare it: `{} == \"{only}\"`", fact.text),
                            span,
                            format!("{} == {}", fact.text, quoted(only)),
                        )
                    }
                    _ => diagnostic,
                });
            }
        }
        Condition::Contains {
            fact,
            value,
            value_span,
        } => {
            let Some(spec) = spec_of(fact, known, out) else {
                return;
            };
            if !spec.shape.is_set() {
                let message = format!(
                    "`{}` is not a set: `contains` asks whether a set has a member",
                    fact.text
                );
                let diagnostic = Diagnostic::error(codes::POLICY_MALFORMED, message, *value_span);
                out.push(if spec.shape == Shape::Text {
                    let span = Span::new(fact.span.start as usize, value_span.end as usize);
                    diagnostic.with_repair(
                        format!("compare it: `{} == \"{value}\"`", fact.text),
                        span,
                        format!("{} == {}", fact.text, quoted(value)),
                    )
                } else {
                    diagnostic
                });
            }
        }
    }
}

/// The fact `fact` names, if it is one, and one the rule can know.
fn spec_of(fact: &Named, known: Known, out: &mut Vec<Diagnostic>) -> Option<&'static FactSpec> {
    let Some(spec) = self::fact(&fact.text) else {
        let message = format!("`{}` is not a fact a policy can ask about", fact.text);
        let diagnostic = Diagnostic::error(codes::POLICY_MALFORMED, message, fact.span);
        let known_names = FACTS.iter().filter(|f| f.known == known).map(|f| f.name);
        out.push(match closest(&fact.text, known_names) {
            Some(near) => diagnostic.with_repair(format!("ask `{near}`"), fact.span, near),
            None => diagnostic,
        });
        return None;
    };
    if spec.known != known {
        let message = match spec.known {
            Known::Admission => format!(
                "`{}` is known at an admission, and this rule is held before a run",
                fact.text
            ),
            Known::Run => format!(
                "`{}` is known before a run, and `deny admit` is held at an admission",
                fact.text
            ),
        };
        out.push(Diagnostic::error(
            codes::POLICY_MALFORMED,
            message,
            fact.span,
        ));
        return None;
    }
    Some(spec)
}

fn check_compare(
    spec: &FactSpec,
    fact: &Named,
    op: Op,
    value: &Literal,
    value_span: Span,
    out: &mut Vec<Diagnostic>,
) {
    let whole_fact = Span::new(fact.span.start as usize, value_span.end as usize);
    match (spec.shape, value) {
        (Shape::Text, Literal::Text(_)) if matches!(op, Op::Eq | Op::Ne) => {}
        (Shape::Text, _) => out.push(Diagnostic::error(
            codes::POLICY_MALFORMED,
            format!(
                "`{}` is a word: compare it with `==` or `!=` and a string",
                fact.text
            ),
            whole_fact,
        )),
        (shape, Literal::Number(number)) if shape.is_number() => {
            if shape != Shape::Dollars && number % BILLION != 0 {
                let whole = number / BILLION;
                out.push(
                    Diagnostic::error(
                        codes::POLICY_MALFORMED,
                        format!("`{}` is a whole number", fact.text),
                        value_span,
                    )
                    .with_repair(
                        format!("write `{whole}`"),
                        value_span,
                        whole.to_string(),
                    ),
                );
            }
        }
        (shape, Literal::Text(text)) if shape.is_number() => {
            let diagnostic = Diagnostic::error(
                codes::POLICY_MALFORMED,
                format!("`{}` is a number: compare it with a number", fact.text),
                value_span,
            );
            out.push(match billionths(text) {
                Some(_) => diagnostic.with_repair(
                    format!("write `{text}` without quotes"),
                    value_span,
                    text.clone(),
                ),
                None => diagnostic,
            });
        }
        (_, Literal::Text(text)) if op == Op::Eq => out.push(
            Diagnostic::error(
                codes::POLICY_MALFORMED,
                format!(
                    "`{}` is a set: ask whether it has a member with `contains`",
                    fact.text
                ),
                whole_fact,
            )
            .with_repair(
                format!("write `{} contains \"{text}\"`", fact.text),
                whole_fact,
                format!("{} contains {}", fact.text, quoted(text)),
            ),
        ),
        _ => out.push(Diagnostic::error(
            codes::POLICY_MALFORMED,
            format!(
                "`{}` is a set: test it with `within [ … ]` or `contains \"…\"`",
                fact.text
            ),
            whole_fact,
        )),
    }
}

// --- The canonical form, and identity --------------------------------------------

/// A string as the canonical form writes it.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// A number, in billionths, as the canonical form writes it: no trailing zeros.
#[must_use]
pub fn number_text(number: u128) -> String {
    let whole = number / BILLION;
    let fraction = number % BILLION;
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:09}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

fn condition_text(condition: &Condition, tightness: u8) -> String {
    let (mine, text) = match condition {
        Condition::Or(a, b) => (
            1,
            format!("{} || {}", condition_text(a, 1), condition_text(b, 2)),
        ),
        Condition::And(a, b) => (
            2,
            format!("{} && {}", condition_text(a, 2), condition_text(b, 3)),
        ),
        // Always in parentheses: `!principal.depth > 2` reads as a negated depth.
        Condition::Not(inner) => (3, format!("!({})", condition_text(inner, 0))),
        Condition::Compare {
            fact, op, value, ..
        } => {
            let value = match value {
                Literal::Text(text) => quoted(text),
                Literal::Number(number) => number_text(*number),
            };
            (4, format!("{} {} {value}", fact.text, op.text()))
        }
        Condition::Within { fact, list, .. } => {
            let listed: Vec<String> = list.iter().map(|item| quoted(item)).collect();
            (4, format!("{} within [{}]", fact.text, listed.join(", ")))
        }
        Condition::Contains { fact, value, .. } => {
            (4, format!("{} contains {}", fact.text, quoted(value)))
        }
    };
    if mine < tightness {
        format!("({text})")
    } else {
        text
    }
}

/// A rule in canonical form: one line.
#[must_use]
pub fn rule_text(rule: &Rule) -> String {
    let mut text = match &rule.what {
        What::DenyEffect(effect) => format!("deny effect {}", effect.text),
        What::Require(condition) => format!("require {}", condition_text(condition, 0)),
        What::DenyAdmit => "deny admit".to_string(),
        What::DenyFlow(flow) => flow.text(),
    };
    if let Some(when) = &rule.when {
        let _ = write!(text, " when {}", condition_text(when, 0));
    }
    text
}

/// A policy in canonical form: what its hash is taken over. Comments and layout are
/// not part of it, and the members of a list are in order, once each.
#[must_use]
pub fn canonical(policy: &Policy) -> String {
    let mut out = format!("policy {} {{\n", policy.name.text);
    for rule in &policy.rules {
        let _ = writeln!(out, "    {}", rule_text(rule));
    }
    out.push('}');
    out
}

/// A policy's identity: the BLAKE3 hash of [`SCHEMA`] and its canonical text.
#[must_use]
pub fn hash(policy: &Policy) -> String {
    ContentHash::of(format!("{SCHEMA}\n{}", canonical(policy)).as_bytes()).to_hex()
}

// --- Deciding ------------------------------------------------------------------

/// Whether a condition holds on `facts`: `None` when a fact it asks about was not
/// stated, which every rule treats as refusing (deny by default, §11.4).
fn holds(condition: &Condition, facts: &Facts) -> Option<bool> {
    match condition {
        Condition::And(a, b) => match (holds(a, facts), holds(b, facts)) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        },
        Condition::Or(a, b) => match (holds(a, facts), holds(b, facts)) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        Condition::Not(inner) => holds(inner, facts).map(|held| !held),
        Condition::Compare {
            fact, op, value, ..
        } => {
            let spec = self::fact(&fact.text)?;
            Some(compare(spec.shape, facts.get(spec.name)?, *op, value))
        }
        Condition::Within { fact, list, .. } => {
            let spec = self::fact(&fact.text)?;
            let Fact::Set(members) = facts.get(spec.name)? else {
                return None;
            };
            Some(match members {
                None => list.contains("*"),
                Some(members) => members
                    .iter()
                    .all(|member| list.iter().any(|listed| covers(spec.shape, listed, member))),
            })
        }
        Condition::Contains { fact, value, .. } => {
            let spec = self::fact(&fact.text)?;
            let Fact::Set(members) = facts.get(spec.name)? else {
                return None;
            };
            Some(match members {
                None => true,
                Some(members) => members
                    .iter()
                    .any(|member| covers(spec.shape, value, member) || member == value),
            })
        }
    }
}

fn compare(shape: Shape, fact: &Fact, op: Op, value: &Literal) -> bool {
    let ordered = |left: u128, right: u128| match op {
        Op::Eq => left == right,
        Op::Ne => left != right,
        Op::Lt => left < right,
        Op::Le => left <= right,
        Op::Gt => left > right,
        Op::Ge => left >= right,
    };
    let scaled = |number: u64| {
        if shape == Shape::Dollars {
            u128::from(number)
        } else {
            u128::from(number) * BILLION
        }
    };
    match (fact, value) {
        (Fact::Text(text), Literal::Text(wanted)) => match op {
            Op::Eq => text == wanted,
            Op::Ne => text != wanted,
            _ => false,
        },
        (Fact::Count(number) | Fact::Limit(Some(number)), Literal::Number(wanted)) => {
            ordered(scaled(*number), *wanted)
        }
        // Unbounded is more than any number.
        (Fact::Limit(None), Literal::Number(_)) => matches!(op, Op::Ne | Op::Gt | Op::Ge),
        _ => false,
    }
}

/// Whether a listed name covers a member: the same, or for hosts the host of a
/// `host:port`, or for paths a path beneath it.
#[must_use]
pub fn covers(shape: Shape, listed: &str, member: &str) -> bool {
    match shape {
        Shape::Hosts => {
            listed == member
                || member
                    .rsplit_once(':')
                    .is_some_and(|(host, _)| host == listed)
        }
        Shape::Paths => {
            let listed = plain_path(listed);
            let member = plain_path(member);
            member == listed || member.starts_with(&format!("{listed}/")) || listed == "."
        }
        _ => listed == member,
    }
}

/// A path written the way two spellings of it compare: `/` between its parts, with no
/// leading `./` and no trailing `/`.
fn plain_path(path: &str) -> String {
    let mut path = path.replace('\\', "/");
    while let Some(rest) = path.strip_prefix("./") {
        path = rest.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        ".".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Why a policy refuses: which policy and rule, and what failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refusal {
    /// The policy's name.
    pub policy: String,
    /// The policy's hash.
    pub hash: String,
    /// The rule, in canonical form.
    pub rule: String,
    /// What made it refuse, in a line.
    pub why: String,
    /// The bound a grant could meet, for a rule that is one comparison of a budget or a
    /// set: what a repair can set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmet: Option<Unmet>,
}

/// A bound a grant could meet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Unmet {
    /// The fact may be at most this: billionths for dollars, a whole number otherwise.
    AtMost {
        /// The fact.
        fact: String,
        /// The most it may be.
        value: u128,
    },
    /// The fact's members must be among these.
    Within {
        /// The fact, a set.
        fact: String,
        /// The members allowed.
        allowed: Vec<String>,
    },
}

impl Unmet {
    /// The bound as a person reads it: `model.usd at most 5`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Unmet::AtMost { fact, value } => {
                let shown = if fact == "model.usd" {
                    number_text(*value)
                } else {
                    (value / BILLION).to_string()
                };
                format!("{fact} at most {shown}")
            }
            Unmet::Within { fact, allowed } => {
                format!("{fact} within [{}]", allowed.join(", "))
            }
        }
    }
}

/// The bound a `require` sets, when it is one comparison a grant can meet.
fn unmet_of(condition: &Condition) -> Option<Unmet> {
    match condition {
        Condition::Compare {
            fact,
            op: Op::Le | Op::Eq,
            value: Literal::Number(value),
            ..
        } => {
            let spec = fact_of(&fact.text)?;
            matches!(spec.shape, Shape::Limit | Shape::Dollars).then(|| Unmet::AtMost {
                fact: spec.name.to_string(),
                value: *value,
            })
        }
        Condition::Within { fact, list, .. } => {
            let spec = fact_of(&fact.text)?;
            Some(Unmet::Within {
                fact: spec.name.to_string(),
                allowed: list.iter().cloned().collect(),
            })
        }
        _ => None,
    }
}

fn fact_of(name: &str) -> Option<&'static FactSpec> {
    fact(name)
}

/// A policy file's policy as the record keeps it: its name, its hash, and its
/// canonical text, from which it can be read again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// The policy's name.
    pub name: String,
    /// Its hash.
    pub hash: String,
    /// Its canonical text.
    pub text: String,
}

/// The policies a run or an admission is held to.
#[derive(Clone, Debug, Default)]
pub struct Policies {
    held: Vec<(Policy, String)>,
}

impl Policies {
    /// Hold these policies, refusing two of one name.
    ///
    /// # Errors
    ///
    /// The name held twice.
    pub fn new(policies: Vec<Policy>) -> Result<Policies, String> {
        let mut seen = BTreeSet::new();
        let mut held = Vec::new();
        for policy in policies {
            if !seen.insert(policy.name.text.clone()) {
                return Err(format!(
                    "two policies are named `{}`: each needs its own name",
                    policy.name.text
                ));
            }
            let hash = hash(&policy);
            held.push((policy, hash));
        }
        Ok(Policies { held })
    }

    /// The policies a journal recorded, read again from their text. Each text must hash
    /// to its recorded hash, or the record was changed.
    ///
    /// # Errors
    ///
    /// What does not read, or does not match its hash.
    pub fn from_notes(notes: &[Note]) -> Result<Policies, String> {
        let mut policies = Vec::new();
        for note in notes {
            let read = read(&note.text);
            if let Some(first) = read.diagnostics.first() {
                return Err(format!(
                    "the recorded policy `{}` does not read: {}",
                    note.name, first.message
                ));
            }
            let [policy] = <[Policy; 1]>::try_from(read.policies)
                .map_err(|_| format!("the recorded policy `{}` is not one policy", note.name))?;
            if hash(&policy) != note.hash || policy.name.text != note.name {
                return Err(format!(
                    "the recorded policy `{}` does not hash to {}: the record was changed",
                    note.name, note.hash
                ));
            }
            policies.push(policy);
        }
        Policies::new(policies)
    }

    /// Whether there are no policies.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Each policy as the record keeps it.
    #[must_use]
    pub fn notes(&self) -> Vec<Note> {
        self.held
            .iter()
            .map(|(policy, hash)| Note {
                name: policy.name.text.clone(),
                hash: hash.clone(),
                text: canonical(policy),
            })
            .collect()
    }

    fn rules(&self) -> impl Iterator<Item = (&Policy, &String, &Rule)> {
        self.held
            .iter()
            .flat_map(|(policy, hash)| policy.rules.iter().map(move |rule| (policy, hash, rule)))
    }

    fn refusal(policy: &Policy, hash: &str, rule: &Rule, why: String) -> Refusal {
        Refusal {
            policy: policy.name.text.clone(),
            hash: hash.to_string(),
            rule: rule_text(rule),
            why,
            unmet: None,
        }
    }

    /// Whether a rule's `when` applies: always without one, and when it holds or asks
    /// about a fact not stated.
    fn applies(rule: &Rule, facts: &Facts) -> bool {
        rule.when
            .as_ref()
            .is_none_or(|when| holds(when, facts) != Some(false))
    }

    /// What refuses a run before it starts, on its grants and principal (`facts`) and
    /// its entry point's row.
    #[must_use]
    pub fn refuse_run(&self, facts: &Facts, row: &BTreeSet<String>) -> Vec<Refusal> {
        let mut refused = Vec::new();
        for (policy, hash, rule) in self.rules() {
            if !Self::applies(rule, facts) {
                continue;
            }
            match &rule.what {
                What::Require(condition) if holds(condition, facts) != Some(true) => {
                    let mut refusal = Self::refusal(
                        policy,
                        hash,
                        rule,
                        format!("the run does not meet `{}`", condition_text(condition, 0)),
                    );
                    refusal.unmet = unmet_of(condition);
                    refused.push(refusal);
                }
                What::DenyEffect(effect) if row.contains(&effect.text) => {
                    refused.push(Self::refusal(
                        policy,
                        hash,
                        rule,
                        format!("the entry point's row holds `{}`", effect.text),
                    ));
                }
                _ => {}
            }
        }
        refused
    }

    /// What refuses performing `effect`, as the principal the facts describe.
    #[must_use]
    pub fn refuse_effect(&self, effect: &str, facts: &Facts) -> Option<Refusal> {
        self.rules()
            .find_map(|(policy, hash, rule)| match &rule.what {
                What::DenyEffect(denied) if denied.text == effect && Self::applies(rule, facts) => {
                    Some(Self::refusal(
                        policy,
                        hash,
                        rule,
                        format!("it denies `{effect}`"),
                    ))
                }
                _ => None,
            })
    }

    /// What refuses an admission, on its report (`facts`).
    #[must_use]
    pub fn refuse_admission(&self, facts: &Facts) -> Vec<Refusal> {
        self.rules()
            .filter(|(_, _, rule)| rule.what == What::DenyAdmit && Self::applies(rule, facts))
            .map(|(policy, hash, rule)| {
                Self::refusal(policy, hash, rule, "the admission meets its `when`".into())
            })
            .collect()
    }

    /// The effects denied outright, by a rule with no `when`: what the checker can hold
    /// a module to without a run.
    #[must_use]
    pub fn denied_outright(&self) -> Vec<(String, Refusal)> {
        self.rules()
            .filter_map(|(policy, hash, rule)| match &rule.what {
                What::DenyEffect(effect) if rule.when.is_none() => Some((
                    effect.text.clone(),
                    Self::refusal(policy, hash, rule, format!("it denies `{}`", effect.text)),
                )),
                _ => None,
            })
            .collect()
    }

    /// What each rule does to an entry point whose row is `row`, under `facts` when a
    /// run's grants and principal were given (M30, `wyrd audit`).
    #[must_use]
    pub fn bearing(&self, row: &BTreeSet<String>, facts: Option<&Facts>) -> Vec<Bearing> {
        self.rules()
            .map(|(policy, hash, rule)| {
                let bears = match (&rule.what, facts) {
                    (What::DenyEffect(effect), _) if !row.contains(&effect.text) => {
                        Bears::DoesNotApply
                    }
                    (What::DenyEffect(_), None) if rule.when.is_some() => Bears::RefusesWhen,
                    (What::DenyEffect(_), None) => Bears::Refuses,
                    (What::DenyEffect(_), Some(facts)) => {
                        if Self::applies(rule, facts) {
                            Bears::Refuses
                        } else {
                            Bears::DoesNotApply
                        }
                    }
                    (What::Require(_), None) => Bears::HeldAgainstGrants,
                    (What::Require(_), Some(facts)) if !Self::applies(rule, facts) => {
                        Bears::DoesNotApply
                    }
                    (What::Require(condition), Some(facts)) => {
                        if holds(condition, facts) == Some(true) {
                            Bears::Met
                        } else {
                            Bears::NotMet
                        }
                    }
                    (What::DenyAdmit, _) => Bears::ForAdmissions,
                    (What::DenyFlow(flow), _) if !flow.reaches(row) => Bears::DoesNotApply,
                    (What::DenyFlow(_), None) if rule.when.is_some() => Bears::RefusesFlowsWhen,
                    (What::DenyFlow(_), None) => Bears::RefusesFlows,
                    (What::DenyFlow(_), Some(facts)) => {
                        if Self::applies(rule, facts) {
                            Bears::RefusesFlows
                        } else {
                            Bears::DoesNotApply
                        }
                    }
                };
                Bearing {
                    policy: policy.name.text.clone(),
                    hash: hash.clone(),
                    rule: rule_text(rule),
                    bears,
                }
            })
            .collect()
    }
}

/// What one rule does to an entry point, as an audit says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Bearing {
    /// The policy's name.
    pub policy: String,
    /// The policy's hash.
    pub hash: String,
    /// The rule, in canonical form.
    pub rule: String,
    /// How it bears on the entry point.
    pub bears: Bears,
}

/// How a rule bears on an entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bears {
    /// A `deny effect` its row holds, outright or as its `when` holds for the run.
    Refuses,
    /// A `deny effect` its row holds, whose `when` depends on the run.
    RefusesWhen,
    /// A `require` the grants given meet.
    Met,
    /// A `require` the grants given do not meet: the run would be refused.
    NotMet,
    /// A `require`, with no grants given to judge it by.
    HeldAgainstGrants,
    /// A `deny admit`: for `wyrd admit`, not a run.
    ForAdmissions,
    /// A `deny flow` whose kind of sink the entry point can send to, outright or as its
    /// `when` holds for the run: held at each sink, for data carrying a label it denies.
    RefusesFlows,
    /// A `deny flow` whose kind of sink the entry point can send to, and whose `when`
    /// depends on the run.
    RefusesFlowsWhen,
    /// A rule that does not reach this entry point, or whose `when` does not hold.
    DoesNotApply,
}

impl Bears {
    /// The bearing as a person reads it.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Bears::Refuses => "refuses this entry point: its row holds the effect",
            Bears::RefusesWhen => {
                "refuses this entry point when its condition holds: its row holds the effect"
            }
            Bears::Met => "met by the grants given",
            Bears::NotMet => "not met by the grants given: the run would be refused",
            Bears::HeldAgainstGrants => "held against the grants a run is given",
            Bears::ForAdmissions => "held at an admission (`wyrd admit`), not a run",
            Bears::RefusesFlows => {
                "held at each sink it covers: data carrying a label it denies is not sent"
            }
            Bears::RefusesFlowsWhen => {
                "held at each sink it covers when its condition holds: data carrying a label \
                 it denies is not sent"
            }
            Bears::DoesNotApply => "does not apply here",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_ok(text: &str) -> Vec<Policy> {
        let read = read(text);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        read.policies
    }

    fn facts(entries: &[(&'static str, Fact)]) -> Facts {
        entries.iter().cloned().collect()
    }

    fn set(members: &[&str]) -> Fact {
        Fact::Set(Some(members.iter().map(|m| (*m).to_string()).collect()))
    }

    const EXAMPLE: &str = r#"
// What the operator holds every run to.
policy ModelSpend {
    require model.usd <= 5.00 when principal.kind == "model"   // dollars
}
policy GitHubOnly { require net.hosts within ["api.github.com", "api.github.com"] }
policy ModelsReadOnly {
    deny effect io.fs.write when principal.kind == "model" || principal.chain contains "agent:reeve"
}
policy TestedContracts { deny admit when contracts.failed > 0 }
"#;

    #[test]
    fn a_policy_file_reads_to_its_canonical_form() {
        let policies = read_ok(EXAMPLE);
        let texts: Vec<String> = policies.iter().map(canonical).collect();
        assert_eq!(
            texts,
            [
                "policy ModelSpend {\n    require model.usd <= 5 when principal.kind == \"model\"\n}",
                "policy GitHubOnly {\n    require net.hosts within [\"api.github.com\"]\n}",
                "policy ModelsReadOnly {\n    deny effect io.fs.write when principal.kind == \"model\" || principal.chain contains \"agent:reeve\"\n}",
                "policy TestedContracts {\n    deny admit when contracts.failed > 0\n}",
            ]
        );
        // The canonical form reads back to itself, with the same hash.
        for policy in &policies {
            let again = read_ok(&canonical(policy));
            assert_eq!(canonical(&again[0]), canonical(policy));
            assert_eq!(hash(&again[0]), hash(policy));
        }
    }

    #[test]
    fn identity_is_content_not_layout() {
        let one = read_ok("policy P { require model.usd <= 5 }");
        let two = read_ok("// a note\npolicy P {\n  require   model.usd<=5.000 // again\n}\n");
        assert_eq!(hash(&one[0]), hash(&two[0]));
        let three = read_ok("policy P { require model.usd <= 6 }");
        assert_ne!(hash(&one[0]), hash(&three[0]));
        assert_eq!(hash(&one[0]).len(), 64);
    }

    #[test]
    fn parentheses_are_kept_only_where_they_change_the_meaning() {
        let policy = &read_ok(
            "policy P { deny effect io.net when (principal.kind == \"a\" || principal.kind == \"b\") && !(principal.depth > 2) }",
        )[0];
        assert_eq!(
            rule_text(&policy.rules[0]),
            "deny effect io.net when (principal.kind == \"a\" || principal.kind == \"b\") && !(principal.depth > 2)"
        );
        let policy = &read_ok(
            "policy P { deny effect io.net when (principal.depth > 1) && (principal.depth < 4) }",
        )[0];
        assert_eq!(
            rule_text(&policy.rules[0]),
            "deny effect io.net when principal.depth > 1 && principal.depth < 4"
        );
    }

    fn malformed(text: &str) -> Vec<Diagnostic> {
        let read = read(text);
        assert!(!read.diagnostics.is_empty(), "{text} read cleanly");
        read.diagnostics
    }

    #[test]
    fn a_name_that_is_not_there_is_refused_with_the_nearest() {
        let found = malformed("policy P { require model.usdd <= 5 }");
        assert_eq!(found[0].code, "W7001");
        assert_eq!(found[0].repair.as_ref().unwrap().replacement, "model.usd");
        let found = malformed("policy P { deny effect io.nett }");
        assert_eq!(found[0].repair.as_ref().unwrap().replacement, "io.net");
        // Run facts in an admission rule, and admission facts in a run rule.
        let found = malformed("policy P { deny admit when model.usd > 1 }");
        assert!(found[0].message.contains("known before a run"), "{found:?}");
        let found = malformed("policy P { require contracts.failed == 0 }");
        assert!(
            found[0].message.contains("known at an admission"),
            "{found:?}"
        );
        // Two of one name.
        let found =
            malformed("policy P { require model.usd <= 1 }\npolicy P { require model.usd <= 2 }");
        assert!(
            found[0].message.contains("a second policy named `P`"),
            "{found:?}"
        );
    }

    #[test]
    fn a_fact_compared_the_wrong_way_is_refused_and_repaired_where_it_can_be() {
        let found = malformed("policy P { require principal.kind within [\"model\"] }");
        assert_eq!(
            found[0].repair.as_ref().unwrap().replacement,
            "principal.kind == \"model\""
        );
        let found = malformed("policy P { require net.hosts == \"a.b\" }");
        assert_eq!(
            found[0].repair.as_ref().unwrap().replacement,
            "net.hosts contains \"a.b\""
        );
        let found = malformed("policy P { require model.calls <= 2.5 }");
        assert_eq!(found[0].repair.as_ref().unwrap().replacement, "2");
        let found = malformed("policy P { require model.usd <= \"5\" }");
        assert_eq!(found[0].repair.as_ref().unwrap().replacement, "5");
        // And what does not parse at all.
        assert_eq!(malformed("policy P { allow everything }")[0].code, "W7001");
        assert_eq!(malformed("policy P { deny admit }")[0].code, "W7001");
        assert_eq!(malformed("require model.usd <= 5")[0].code, "W7001");
    }

    fn run_facts(kind: &str, usd: Option<u64>) -> Facts {
        facts(&[
            ("principal.kind", Fact::Text(kind.into())),
            ("principal.depth", Fact::Count(2)),
            (
                "principal.chain",
                set(&["human:satchel", &format!("{kind}:x")]),
            ),
            ("net.hosts", set(&["api.github.com:443"])),
            ("net.methods", Fact::Set(None)),
            ("net.requests", Fact::Limit(None)),
            ("fs.read", set(&["examples/data"])),
            ("fs.write", set(&["out"])),
            ("model.ids", set(&["anthropic/x"])),
            ("model.calls", Fact::Limit(Some(3))),
            ("model.tokens", Fact::Limit(None)),
            ("model.usd", Fact::Limit(usd)),
        ])
    }

    #[test]
    fn a_run_is_refused_by_what_it_does_not_meet() {
        let held = Policies::new(read_ok(EXAMPLE)).unwrap();
        let row: BTreeSet<String> = ["io.net".to_string()].into();
        // A model with no dollar budget: unbounded, so not at most $5.
        let refused = held.refuse_run(&run_facts("model", None), &row);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0].policy, "ModelSpend");
        assert_eq!(
            refused[0].unmet,
            Some(Unmet::AtMost {
                fact: "model.usd".into(),
                value: 5 * BILLION
            })
        );
        // $4.50 meets it; a human is not held to it at all.
        assert!(held
            .refuse_run(&run_facts("model", Some(4_500_000_000)), &row)
            .is_empty());
        assert!(held.refuse_run(&run_facts("human", None), &row).is_empty());
        // `api.github.com:443` is within `api.github.com`; another host is not.
        let mut elsewhere = run_facts("human", None);
        elsewhere.insert("net.hosts", set(&["api.github.com", "example.com"]));
        let refused = held.refuse_run(&elsewhere, &row);
        assert_eq!(refused[0].policy, "GitHubOnly");
        elsewhere.insert("net.hosts", Fact::Set(None));
        assert_eq!(
            held.refuse_run(&elsewhere, &row)[0].policy,
            "GitHubOnly",
            "net=* is every host"
        );
    }

    #[test]
    fn an_effect_is_refused_for_the_principal_acting_and_a_row_before_the_run() {
        let held = Policies::new(read_ok(EXAMPLE)).unwrap();
        assert!(held
            .refuse_effect("io.fs.write", &run_facts("human", None))
            .is_none());
        let refused = held
            .refuse_effect("io.fs.write", &run_facts("model", Some(1)))
            .unwrap();
        assert_eq!(refused.policy, "ModelsReadOnly");
        assert!(held
            .refuse_effect("io.fs.read", &run_facts("model", Some(1)))
            .is_none());
        // Before the run: the entry row holds the effect, for the run's own principal.
        let row: BTreeSet<String> = ["io.fs.write".to_string()].into();
        let refused = held.refuse_run(&run_facts("model", Some(1)), &row);
        assert_eq!(refused[0].policy, "ModelsReadOnly");
        // Outright: no `when`.
        let outright = Policies::new(read_ok("policy N { deny effect io.net }")).unwrap();
        assert_eq!(outright.denied_outright()[0].0, "io.net");
        assert!(held.denied_outright().is_empty());
    }

    #[test]
    fn a_fact_not_stated_refuses() {
        let held = Policies::new(read_ok("policy P { require model.usd <= 5 }")).unwrap();
        assert_eq!(held.refuse_run(&Facts::new(), &BTreeSet::new()).len(), 1);
        let held = Policies::new(read_ok(
            "policy P { deny effect io.net when principal.kind == \"model\" }",
        ))
        .unwrap();
        assert!(held.refuse_effect("io.net", &Facts::new()).is_some());
    }

    #[test]
    fn an_admission_is_refused_on_its_report() {
        let held = Policies::new(read_ok(EXAMPLE)).unwrap();
        let report = |failed| {
            facts(&[
                ("contracts.failed", Fact::Count(failed)),
                ("contracts.held", Fact::Count(4)),
                ("contracts.untested", Fact::Count(1)),
                ("holes", Fact::Count(0)),
                ("author.kind", Fact::Text("model".into())),
                ("author.chain", set(&["human:satchel", "model:x"])),
            ])
        };
        assert!(held.refuse_admission(&report(0)).is_empty());
        let refused = held.refuse_admission(&report(1));
        assert_eq!(refused[0].policy, "TestedContracts");
        assert_eq!(refused[0].rule, "deny admit when contracts.failed > 0");
    }

    #[test]
    fn paths_are_within_what_they_are_beneath() {
        assert!(covers(Shape::Paths, "out", "out/reports"));
        assert!(covers(Shape::Paths, "./out/", "out"));
        assert!(covers(Shape::Paths, "out", "out\\reports"));
        assert!(!covers(Shape::Paths, "out", "outside"));
        assert!(covers(Shape::Hosts, "api.github.com", "api.github.com:443"));
        assert!(!covers(
            Shape::Hosts,
            "api.github.com:443",
            "api.github.com"
        ));
    }

    #[test]
    fn notes_read_back_and_a_changed_one_is_refused() {
        let held = Policies::new(read_ok(EXAMPLE)).unwrap();
        let notes = held.notes();
        let again = Policies::from_notes(&notes).unwrap();
        assert_eq!(again.notes(), notes);
        let mut changed = notes.clone();
        changed[0].text = changed[0].text.replace("<= 5", "<= 50");
        assert!(Policies::from_notes(&changed)
            .unwrap_err()
            .contains("does not hash"));
    }

    #[test]
    fn every_number_reads_exactly() {
        assert_eq!(billionths("5"), Some(5 * BILLION));
        assert_eq!(billionths("0.000000001"), Some(1));
        assert_eq!(billionths("1_000"), Some(1000 * BILLION));
        assert_eq!(billionths("0.0000000001"), None);
        assert_eq!(number_text(4_500_000_000), "4.5");
        assert_eq!(number_text(5 * BILLION), "5");
    }
}

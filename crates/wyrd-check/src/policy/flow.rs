//! Flow rules (M34, ADR-0043, §11.4): `deny flow`, a policy's rule over the labels data
//! carries and the sink it is given to.
//!
//! ```text
//! deny flow [{label, …}] [to fs | net | model] [except ["<place>", …]] [when <condition>]
//! ```
//!
//! A run holds labeled data at every operation that sends it out (§11.3, ADR-0036): a
//! label goes only where a `--clear` flag lets it. A flow rule bounds that from above.
//! Data carrying a label the rule names (any label, where it names none), about to go
//! to a sink of the kind it names (any kind, where it names none), at a place it does
//! not except, is refused, whatever was cleared. A clearance is the operator's word for
//! one run; a flow rule is what no run's clearances may open.
//!
//! This module reads a flow rule, writes its canonical form, and decides it. Where a
//! sink is, is the run's to say (a real path, a host, a model), so deciding takes that
//! as a question it asks. Like every policy rule, it can only refuse (ADR-0034).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::Serialize;
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::{Span, TokenKind};

use super::{quoted, Facts, Parser, Policies, Refusal, Rule, What};
use crate::names::closest;
use crate::place::{Place, Sink};

/// The words that can follow `deny flow` and are not a label written without its
/// braces: the rule's own clauses, and what starts the next rule.
const CLAUSES: [&str; 6] = ["to", "except", "when", "unless", "deny", "require"];

/// A flow rule: the labels it denies, the kind of sink it covers, and the places it
/// lets data go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowRule {
    /// The labels it denies, in name order: every label, where it names none.
    pub labels: BTreeSet<String>,
    /// The kind of sink it covers: every kind, where it names none.
    pub to: Option<Sink>,
    /// The places it lets data go, each as a `--clear` names one.
    pub except: BTreeSet<Place>,
}

impl FlowRule {
    /// Whether the rule covers a sink of `kind`.
    #[must_use]
    pub fn covers(&self, kind: Sink) -> bool {
        self.to.is_none_or(|to| to == kind)
    }

    /// Whether the rule denies `label`: one it names, or any, where it names none.
    #[must_use]
    pub fn names(&self, label: &str) -> bool {
        self.labels.is_empty() || self.labels.contains(label)
    }

    /// Whether an entry point whose row is `row` can perform an operation that sends to
    /// a sink the rule covers.
    #[must_use]
    pub fn reaches(&self, row: &BTreeSet<String>) -> bool {
        Sink::ALL
            .into_iter()
            .filter(|kind| self.covers(*kind))
            .any(|kind| kind.effects().iter().any(|effect| row.contains(*effect)))
    }

    /// The rule in canonical form, before its `when`: labels and places in order, once
    /// each, and a clause that says nothing left out.
    pub(super) fn text(&self) -> String {
        let mut text = String::from("deny flow");
        if !self.labels.is_empty() {
            let labels: Vec<&str> = self.labels.iter().map(String::as_str).collect();
            let _ = write!(text, " {{{}}}", labels.join(", "));
        }
        if let Some(to) = self.to {
            let _ = write!(text, " to {}", to.word());
        }
        if !self.except.is_empty() {
            let places: Vec<String> = self
                .except
                .iter()
                .map(|place| quoted(&place.written()))
                .collect();
            let _ = write!(text, " except [{}]", places.join(", "));
        }
        text
    }
}

// --- Reading -------------------------------------------------------------------

impl Parser<'_> {
    /// A flow rule, after `deny flow`: its labels, its kind of sink, and the places it
    /// excepts. Its `when` is read with every other rule's.
    pub(super) fn flow(&mut self) -> Option<FlowRule> {
        let mut rule = FlowRule::default();
        match self.peek().clone() {
            TokenKind::LBrace => rule.labels = self.labels()?,
            // `deny flow pii to model`: a label without its braces.
            TokenKind::Ident(word) if !CLAUSES.contains(&word.as_str()) => {
                let span = self.span();
                let set = format!("{{{word}}}");
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::POLICY_MALFORMED,
                        format!("the labels a flow rule denies are written as a set: `{set}`"),
                        span,
                    )
                    .with_repair(format!("write `{set}`"), span, set),
                );
                self.bump();
                rule.labels.insert(word);
            }
            _ => {}
        }
        if self.at_word("to") {
            self.bump();
            rule.to = Some(self.sink()?);
        }
        if self.at_word("except") {
            self.bump();
            rule.except = self.places(rule.to)?;
        }
        if self.at_word("unless") {
            self.malformed(
                "a flow rule has no `unless`: a declassification takes the label off, and the \
                 rule lets what no longer carries it go",
            );
            return None;
        }
        Some(rule)
    }

    /// `{a, b}`: the labels a flow rule denies. `{}` and `{*}` name no label a rule can
    /// deny; the repair takes the braces out, which is how every label is written.
    fn labels(&mut self) -> Option<BTreeSet<String>> {
        let open = self.span();
        self.bump();
        let mut labels = BTreeSet::new();
        loop {
            match self.peek().clone() {
                TokenKind::RBrace => {
                    let whole = Span::new(open.start as usize, self.span().end as usize);
                    self.bump();
                    if labels.is_empty() {
                        self.every_label(whole, "`{}` names no label for a flow rule to deny");
                    }
                    return Some(labels);
                }
                TokenKind::Star if labels.is_empty() => {
                    self.bump();
                    if *self.peek() != TokenKind::RBrace {
                        self.malformed("a set of labels is written `{pii, internal}`");
                        self.close_set();
                        return None;
                    }
                    let whole = Span::new(open.start as usize, self.span().end as usize);
                    self.bump();
                    self.every_label(whole, "`{*}` is not a set of labels");
                    return Some(labels);
                }
                TokenKind::Ident(name) => {
                    self.bump();
                    labels.insert(name);
                }
                TokenKind::Str(text) => {
                    let span = self.span();
                    let diagnostic = Diagnostic::error(
                        codes::POLICY_MALFORMED,
                        "a label is a name, not a string: `{pii}`",
                        span,
                    );
                    let named = text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    self.diagnostics.push(if named {
                        diagnostic.with_repair(format!("write `{text}`"), span, text.clone())
                    } else {
                        diagnostic
                    });
                    self.bump();
                    labels.insert(text);
                }
                _ => {
                    self.malformed("a set of labels is written `{pii, internal}`");
                    self.close_set();
                    return None;
                }
            }
            match self.peek().clone() {
                TokenKind::Comma => {
                    self.bump();
                }
                TokenKind::RBrace => {}
                // The rest of the rule begins, and the set was never closed.
                TokenKind::Ident(word) if CLAUSES.contains(&word.as_str()) => {
                    self.left_out(
                        format!("a set of labels closes with `}}` before `{word}`"),
                        "}",
                    );
                    return Some(labels);
                }
                // Two labels side by side: the comma between them is what is missing.
                TokenKind::Ident(_) | TokenKind::Str(_) => {
                    self.left_out("the labels of a set are separated by `,`", ",");
                }
                _ => {
                    self.malformed("the labels of a set are separated by `,`");
                    self.close_set();
                    return None;
                }
            }
        }
    }

    /// What was left out between the token before and this one, with the edit that
    /// writes it straight after the token before. The reading goes on as if it were
    /// there.
    fn left_out(&mut self, message: impl Into<String>, missing: &str) {
        let here = self.span();
        let after = self
            .at
            .checked_sub(1)
            .and_then(|before| self.tokens.get(before))
            .map_or(here.start, |token| token.span.end) as usize;
        self.diagnostics.push(
            Diagnostic::error(codes::POLICY_MALFORMED, message, here).with_repair(
                format!("write the `{missing}`"),
                Span::new(after, after),
                missing,
            ),
        );
    }

    /// The diagnostic for a set of labels that names none: every label is written by
    /// naming none, so the repair takes the set out.
    fn every_label(&mut self, set: Span, what: &str) {
        self.diagnostics.push(
            Diagnostic::error(
                codes::POLICY_MALFORMED,
                format!(
                    "{what}: a rule that names no label denies every label, written `deny flow` \
                     with no set"
                ),
                set,
            )
            .with_repair("take the set out, for every label", set, ""),
        );
    }

    /// Skip to the end of a set of labels that did not read, so that its `}` is not
    /// taken for the policy's.
    fn close_set(&mut self) {
        while !matches!(
            self.peek(),
            TokenKind::Eof | TokenKind::Policy | TokenKind::RBrace
        ) && !self.at_word("deny")
            && !self.at_word("require")
        {
            self.at += 1;
        }
        if *self.peek() == TokenKind::RBrace {
            self.at += 1;
        }
    }

    /// The kind of sink after `to`: `fs`, `net`, or `model`.
    fn sink(&mut self) -> Option<Sink> {
        let span = self.span();
        match self.peek().clone() {
            TokenKind::Ident(word) => {
                self.bump();
                if let Some(sink) = Sink::named(&word) {
                    return Some(sink);
                }
                let words = Sink::ALL.map(Sink::word);
                let near = words
                    .iter()
                    .copied()
                    .find(|known| known.eq_ignore_ascii_case(&word))
                    .or_else(|| closest(&word, words.iter().copied()));
                let diagnostic = Diagnostic::error(
                    codes::POLICY_MALFORMED,
                    format!(
                        "`{word}` is not a kind of sink: a flow goes `to fs`, `to net`, or \
                         `to model`"
                    ),
                    span,
                );
                self.diagnostics.push(match near {
                    Some(near) => diagnostic.with_repair(format!("write `{near}`"), span, near),
                    None => diagnostic,
                });
                near.and_then(Sink::named)
            }
            TokenKind::Str(_) => {
                self.malformed(
                    "`to` names a kind of sink, `fs`, `net`, or `model`: the places a rule lets \
                     data go are listed after `except`",
                );
                None
            }
            _ => {
                self.malformed("`to` is followed by a kind of sink: `fs`, `net`, or `model`");
                None
            }
        }
    }

    /// `["net:crm.example.com", "fs:out"]` after `except`: the places the rule lets data
    /// go. In a rule of one kind of sink, each has to be a place of that kind.
    fn places(&mut self, to: Option<Sink>) -> Option<BTreeSet<Place>> {
        if *self.peek() != TokenKind::LBracket {
            let message = "`except` is followed by the places the rule lets data go: \
                           `except [\"net:crm.example.com\"]`";
            // One place written without its brackets: the list of it is what was meant.
            if let TokenKind::Str(text) = self.peek().clone() {
                let span = self.span();
                let list = format!("[{}]", quoted(&text));
                self.diagnostics.push(
                    Diagnostic::error(codes::POLICY_MALFORMED, message, span).with_repair(
                        format!("write `{list}`"),
                        span,
                        list,
                    ),
                );
                self.bump();
                return Some(self.place(&text, span, to).into_iter().collect());
            }
            self.malformed(message);
            return None;
        }
        self.bump();
        let mut places = BTreeSet::new();
        loop {
            match self.peek().clone() {
                TokenKind::RBracket => {
                    self.bump();
                    return Some(places);
                }
                TokenKind::Str(text) => {
                    let span = self.span();
                    self.bump();
                    if let Some(place) = self.place(&text, span, to) {
                        places.insert(place);
                    }
                    match self.peek() {
                        TokenKind::Comma => {
                            self.bump();
                        }
                        TokenKind::RBracket => {}
                        // Two places side by side: the comma between them is missing.
                        TokenKind::Str(_) => {
                            self.left_out("the places of a list are separated by `,`", ",");
                        }
                        _ => {
                            self.malformed("the places of a list are separated by `,`");
                            return None;
                        }
                    }
                }
                _ => {
                    self.malformed(
                        "a list of places holds strings: `[\"net:crm.example.com\", \"fs:out\"]`",
                    );
                    return None;
                }
            }
        }
    }

    /// One excepted place, checked: it reads as a place, data can be sent to it, and it
    /// is of the kind of sink the rule covers.
    fn place(&mut self, text: &str, span: Span, to: Option<Sink>) -> Option<Place> {
        let refuse = |message: String| Diagnostic::error(codes::POLICY_MALFORMED, message, span);
        let place = match Place::parse(text) {
            Ok(place) => place,
            Err(why) => {
                // In a rule of one kind, a bare name is most likely a place of that kind.
                let meant = to
                    .map(|sink| format!("{}:{text}", sink.word()))
                    .filter(|meant| Place::parse(meant).is_ok());
                self.diagnostics.push(match meant {
                    Some(meant) => {
                        refuse(why).with_repair(format!("write `{meant}`"), span, quoted(&meant))
                    }
                    None => refuse(why),
                });
                return None;
            }
        };
        let Some(sink) = place.sink() else {
            self.diagnostics.push(refuse(format!(
                "`{text}`: the environment is a source, and nothing is sent to it"
            )));
            return None;
        };
        if let Some(to) = to.filter(|to| *to != sink) {
            self.diagnostics.push(refuse(format!(
                "`{text}` is not a `{}` place, and this rule covers only what goes `to {}`: it \
                 would except nothing",
                to.word(),
                to.word()
            )));
            return None;
        }
        Some(place)
    }
}

// --- Deciding ------------------------------------------------------------------

/// A flow a policy refuses: which rule, and the labels it denies of those the data
/// carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FlowRefusal {
    /// The policy and the rule.
    pub refusal: Refusal,
    /// The labels the rule denies, of those the data carries, in name order.
    pub labels: Vec<String>,
}

/// One flow rule a run is held to, as `wyrd audit` reads it.
#[derive(Clone, Debug)]
pub struct HeldFlow<'p> {
    /// Its place among all the rules held, in the order [`Policies::bearing`] lists them.
    pub position: usize,
    /// The policy's name.
    pub policy: &'p str,
    /// The policy's hash.
    pub hash: &'p str,
    /// The rule: its labels, its kind of sink, and the places it excepts.
    pub flow: &'p FlowRule,
    rule: &'p Rule,
}

impl HeldFlow<'_> {
    /// Whether the rule has a `when`, so that it depends on the principal acting.
    #[must_use]
    pub fn conditional(&self) -> bool {
        self.rule.when.is_some()
    }

    /// Whether the rule applies for the run and the principal `facts` describe: always
    /// without a `when`, and when it holds or asks about a fact not stated.
    #[must_use]
    pub fn applies(&self, facts: &Facts) -> bool {
        Policies::applies(self.rule, facts)
    }

    /// The rule in canonical form.
    #[must_use]
    pub fn text(&self) -> String {
        super::rule_text(self.rule)
    }
}

impl Policies {
    /// Whether any policy held has a flow rule: what a run asks before it gathers the
    /// facts one is decided on.
    #[must_use]
    pub fn denies_flows(&self) -> bool {
        self.rules()
            .any(|(_, _, rule)| matches!(rule.what, What::DenyFlow(_)))
    }

    /// Each flow rule held, in the order written.
    #[must_use]
    pub fn flows(&self) -> Vec<HeldFlow<'_>> {
        self.rules()
            .enumerate()
            .filter_map(|(position, (policy, hash, rule))| match &rule.what {
                What::DenyFlow(flow) => Some(HeldFlow {
                    position,
                    policy: &policy.name.text,
                    hash,
                    flow,
                    rule,
                }),
                _ => None,
            })
            .collect()
    }

    /// Every `fs:` path a flow rule excepts, once each, in order: what a run resolves
    /// before it starts, as it does the paths its clearances name, so that an exception
    /// is held to where a path really is.
    #[must_use]
    pub fn flow_paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self
            .flows()
            .iter()
            .flat_map(|held| held.flow.except.iter())
            .filter_map(|place| match place {
                Place::Fs(path) => Some(path.as_str()),
                _ => None,
            })
            .collect();
        paths.sort_unstable();
        paths.dedup();
        paths
    }

    /// What refuses sending data that carries `carried` to a sink of `kind`, as the
    /// principal `facts` describe: the first rule, in the order written, that denies one
    /// of the labels there. `at` says whether the sink is at a place, which is the
    /// run's to decide, as it decides whether a clearance covers it. Data that carries
    /// no label is no flow, and no rule refuses it.
    #[must_use]
    pub fn refuse_flow(
        &self,
        carried: &[&str],
        kind: Sink,
        at: &dyn Fn(&Place) -> bool,
        facts: &Facts,
    ) -> Option<FlowRefusal> {
        self.rules().find_map(|(policy, hash, rule)| {
            let What::DenyFlow(flow) = &rule.what else {
                return None;
            };
            if !flow.covers(kind) {
                return None;
            }
            let labels: Vec<String> = carried
                .iter()
                .filter(|label| flow.names(label))
                .map(|label| (*label).to_string())
                .collect();
            if labels.is_empty() || flow.except.iter().any(at) || !Self::applies(rule, facts) {
                return None;
            }
            let named: Vec<String> = labels.iter().map(|label| format!("`{label}`")).collect();
            let why = format!(
                "it denies data labeled {} to {}",
                named.join(", "),
                kind.sending()
            );
            Some(FlowRefusal {
                refusal: Self::refusal(policy, hash, rule, why),
                labels,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{canonical, hash, read, rule_text, Bears, Fact, Note, Policy};
    use super::*;

    fn read_ok(text: &str) -> Vec<Policy> {
        let read = read(text);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        read.policies
    }

    fn rule_of(text: &str) -> String {
        rule_text(&read_ok(&format!("policy P {{ {text} }}"))[0].rules[0])
    }

    fn malformed(rule: &str) -> Vec<Diagnostic> {
        let read = read(&format!("policy P {{ {rule} }}"));
        assert!(!read.diagnostics.is_empty(), "`{rule}` read cleanly");
        for diagnostic in &read.diagnostics {
            assert_eq!(diagnostic.code, "W7001", "{diagnostic:?}");
        }
        read.diagnostics
    }

    /// The source with the first diagnostic's repair applied.
    fn repaired(rule: &str) -> String {
        let source = format!("policy P {{ {rule} }}");
        let found = read(&source).diagnostics;
        let repair = found[0]
            .repair
            .as_ref()
            .unwrap_or_else(|| panic!("no repair: {found:?}"));
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        format!(
            "{}{}{}",
            &source[..start],
            repair.replacement,
            &source[end..]
        )
    }

    fn held(text: &str) -> Policies {
        Policies::new(read_ok(text)).unwrap()
    }

    fn acting(kind: &str) -> Facts {
        [("principal.kind", Fact::Text(kind.to_string()))].into()
    }

    /// Whether a sink is at a place, for a sink named as a place is.
    fn at(here: &'static str) -> impl Fn(&Place) -> bool {
        move |place: &Place| place.written() == here
    }

    #[test]
    fn a_flow_rule_reads_to_its_canonical_form() {
        for (written, canonical) in [
            ("deny flow", "deny flow"),
            ("deny flow {pii}", "deny flow {pii}"),
            ("deny flow to model", "deny flow to model"),
            (
                "deny flow { pii , internal, pii, } to net",
                "deny flow {internal, pii} to net",
            ),
            (
                "deny flow {pii} to net except [\"net:CRM.example.com\", \"net:a.example\", \"net:a.example\"]",
                "deny flow {pii} to net except [\"net:a.example\", \"net:crm.example.com\"]",
            ),
            (
                "deny flow {pii} except [\"model:anthropic/claude-opus-5-5\", \"fs:out/reports\"]",
                "deny flow {pii} except [\"fs:out/reports\", \"model:anthropic/claude-opus-5-5\"]",
            ),
            // An empty list excepts nothing, so it is not part of the rule.
            ("deny flow {pii} to fs except []", "deny flow {pii} to fs"),
            (
                "deny flow to model when principal.kind == \"agent\"",
                "deny flow to model when principal.kind == \"agent\"",
            ),
            (
                "deny flow {pii} to fs except [\"fs:C:\\\\srv\\\\out\"] when principal.depth > 1",
                "deny flow {pii} to fs except [\"fs:C:\\\\srv\\\\out\"] when principal.depth > 1",
            ),
        ] {
            assert_eq!(rule_of(written), canonical, "{written}");
            // The canonical form reads back to itself.
            assert_eq!(rule_of(canonical), canonical, "{canonical}");
        }
    }

    #[test]
    fn a_flow_rules_identity_is_its_content() {
        let one = &read_ok("policy P { deny flow {pii, internal} to net except [\"net:a.b\"] }")[0];
        let two = &read_ok(
            "// customer data\npolicy P {\n  deny flow {internal,pii}\n    to net // only\n    except [ \"net:A.B\" ]\n}",
        )[0];
        assert_eq!(hash(one), hash(two));
        assert_eq!(
            canonical(one),
            "policy P {\n    deny flow {internal, pii} to net except [\"net:a.b\"]\n}"
        );
        for other in [
            "policy P { deny flow {pii} to net except [\"net:a.b\"] }",
            "policy P { deny flow {pii, internal} to model }",
            "policy P { deny flow {pii, internal} to net }",
            "policy P { deny flow {pii, internal} to net except [\"net:a.b\"] when principal.depth > 1 }",
        ] {
            assert_ne!(hash(one), hash(&read_ok(other)[0]), "{other}");
        }
    }

    #[test]
    fn what_does_not_read_is_refused_with_the_edit_that_makes_it_read() {
        for (written, says, fixed) in [
            (
                "deny flow pii to model",
                "written as a set",
                "deny flow {pii} to model",
            ),
            (
                "deny flow {} to model",
                "names no label",
                "deny flow  to model",
            ),
            (
                "deny flow {*} to model",
                "is not a set of labels",
                "deny flow  to model",
            ),
            (
                "deny flow {\"pii\"} to model",
                "a label is a name",
                "deny flow {pii} to model",
            ),
            (
                "deny flow {pii} to Model",
                "is not a kind of sink",
                "deny flow {pii} to model",
            ),
            (
                "deny flow {pii} to nets",
                "is not a kind of sink",
                "deny flow {pii} to net",
            ),
            (
                "deny flow {pii} to net except [\"crm.example.com\"]",
                "is not a place",
                "deny flow {pii} to net except [\"net:crm.example.com\"]",
            ),
            // What was left out, where only one thing can have been.
            (
                "deny flow {pii internal} to model",
                "separated by `,`",
                "deny flow {pii, internal} to model",
            ),
            (
                "deny flow {pii, internal to model",
                "closes with `}` before `to`",
                "deny flow {pii, internal} to model",
            ),
            (
                "deny flow {pii} except [\"net:a.b\" \"net:c.d\"]",
                "separated by `,`",
                "deny flow {pii} except [\"net:a.b\", \"net:c.d\"]",
            ),
            (
                "deny flow {pii} to fs except \"fs:C:\\\\srv\\\\out\"",
                "`except` is followed by the places",
                "deny flow {pii} to fs except [\"fs:C:\\\\srv\\\\out\"]",
            ),
        ] {
            let found = malformed(written);
            assert!(found[0].message.contains(says), "{written}: {found:?}");
            let source = repaired(written);
            assert_eq!(source, format!("policy P {{ {fixed} }}"), "{written}");
            assert!(read(&source).diagnostics.is_empty(), "{source}");
        }
    }

    #[test]
    fn what_no_edit_can_guess_is_refused_and_says_why() {
        for (written, says) in [
            ("deny flow {pii} to", "followed by a kind of sink"),
            ("deny flow {pii} to \"model:a/b\"", "listed after `except`"),
            ("deny flow {pii} to disk", "is not a kind of sink"),
            ("deny flow {pii} except [\"out\"]", "is not a place"),
            (
                "deny flow {pii} except [\"env:TOKEN\"]",
                "the environment is a source",
            ),
            (
                "deny flow {pii} to net except [\"fs:out\"]",
                "is not a `net` place",
            ),
            ("deny flow {pii} except [net]", "holds strings"),
            ("deny flow {pii} except net", "followed by the places"),
            ("deny flow {pii, 3}", "a set of labels is written"),
            ("deny flow {\"two words\"}", "a label is a name"),
            ("deny flow {pii} unless declassified", "has no `unless`"),
        ] {
            let found = malformed(written);
            assert!(found[0].message.contains(says), "{written}: {found:?}");
            assert_eq!(found[0].repair, None, "{written}");
        }
        // A rule's `when` is read as every rule's is, with what that refuses.
        for (written, says) in [
            (
                "deny flow {pii} to model when model.usdd > 1",
                "is not a fact",
            ),
            (
                "deny flow {pii} when contracts.failed > 0",
                "known at an admission",
            ),
        ] {
            let found = malformed(written);
            assert!(found[0].message.contains(says), "{written}: {found:?}");
        }
        // A set that does not close does not take the policy's brace for its own.
        let found = read("policy P { deny flow {pii, 3} to model }\npolicy Q { deny flow }");
        assert_eq!(found.diagnostics.len(), 1, "{:?}", found.diagnostics);
        assert_eq!(found.policies.len(), 2);
    }

    #[test]
    fn a_rule_denies_the_labels_it_names_at_the_sinks_it_covers() {
        let policies = held(
            "policy NoPii { deny flow {pii, health} to model }\n\
             policy Nothing { deny flow {secret} }",
        );
        let nowhere = |_: &Place| false;
        let refused = |carried: &[&str], kind: Sink| {
            policies
                .refuse_flow(carried, kind, &nowhere, &Facts::new())
                .map(|found| (found.refusal.policy, found.labels))
        };
        // Any one of the labels it names is enough, and only those are named.
        assert_eq!(
            refused(&["internal", "pii"], Sink::Model),
            Some(("NoPii".to_string(), vec!["pii".to_string()]))
        );
        assert_eq!(
            refused(&["health", "pii"], Sink::Model).unwrap().1,
            ["health", "pii"]
        );
        // A label it does not name, a sink it does not cover, and data with no label.
        assert_eq!(refused(&["internal"], Sink::Model), None);
        assert_eq!(refused(&["pii"], Sink::Net), None);
        assert_eq!(refused(&[], Sink::Model), None);
        // A rule that names no kind of sink covers each.
        for kind in Sink::ALL {
            assert_eq!(refused(&["secret"], kind).unwrap().0, "Nothing");
        }
        let refusal = policies
            .refuse_flow(&["pii"], Sink::Model, &nowhere, &Facts::new())
            .unwrap()
            .refusal;
        assert_eq!(refusal.rule, "deny flow {health, pii} to model");
        assert_eq!(refusal.hash.len(), 64);
        assert_eq!(
            refusal.why,
            "it denies data labeled `pii` to a call of a model"
        );
    }

    #[test]
    fn a_rule_that_names_no_label_denies_every_label() {
        let policies = held("policy P { deny flow to net }");
        let nowhere = |_: &Place| false;
        let found = policies
            .refuse_flow(&["a", "b"], Sink::Net, &nowhere, &Facts::new())
            .unwrap();
        assert_eq!(found.labels, ["a", "b"]);
        assert!(policies
            .refuse_flow(&["a"], Sink::Fs, &nowhere, &Facts::new())
            .is_none());
        assert!(policies
            .refuse_flow(&[], Sink::Net, &nowhere, &Facts::new())
            .is_none());
    }

    #[test]
    fn an_excepted_place_lets_it_go_and_only_there() {
        let policies = held(
            "policy P { deny flow {pii} except [\"net:crm.example.com\", \"fs:out/reports\"] }",
        );
        let refused = |kind: Sink, here: &'static str| {
            policies
                .refuse_flow(&["pii"], kind, &at(here), &Facts::new())
                .is_some()
        };
        assert!(!refused(Sink::Net, "net:crm.example.com"));
        assert!(refused(Sink::Net, "net:elsewhere.example"));
        assert!(!refused(Sink::Fs, "fs:out/reports"));
        assert!(refused(Sink::Fs, "fs:out"));
        assert!(refused(Sink::Model, "model:anthropic/x"));
        assert_eq!(policies.flow_paths(), ["out/reports"]);
        assert!(held("policy P { deny flow {pii} to model }")
            .flow_paths()
            .is_empty());
    }

    #[test]
    fn a_when_holds_the_rule_to_the_principal_acting() {
        let policies = held("policy P { deny flow to model when principal.kind == \"agent\" }");
        let nowhere = |_: &Place| false;
        let refused = |facts: &Facts| {
            policies
                .refuse_flow(&["pii"], Sink::Model, &nowhere, facts)
                .is_some()
        };
        assert!(refused(&acting("agent")));
        assert!(!refused(&acting("human")));
        // A fact not stated refuses, as it does for every rule.
        assert!(refused(&Facts::new()));
    }

    #[test]
    fn the_first_rule_that_denies_is_the_one_named() {
        let policies = held(
            "policy First { deny flow {internal} to fs }\n\
             policy Second { deny flow {pii} to fs\n deny flow {internal} to fs }",
        );
        let nowhere = |_: &Place| false;
        let found = policies
            .refuse_flow(&["internal", "pii"], Sink::Fs, &nowhere, &Facts::new())
            .unwrap();
        assert_eq!(found.refusal.policy, "First");
        assert_eq!(found.labels, ["internal"]);
        let found = policies
            .refuse_flow(&["pii"], Sink::Fs, &nowhere, &Facts::new())
            .unwrap();
        assert_eq!(found.refusal.policy, "Second");
    }

    #[test]
    fn a_flow_rule_is_on_the_record_with_its_policy_and_reads_back() {
        let policies = held(
            "policy P {\n  require model.usd <= 5\n  deny flow {pii} to net except [\"net:a.b\"] when principal.depth > 1\n}",
        );
        let notes = policies.notes();
        assert!(notes[0]
            .text
            .contains("deny flow {pii} to net except [\"net:a.b\"]"));
        let again = Policies::from_notes(&notes).unwrap();
        assert_eq!(again.notes(), notes);
        assert_eq!(again.flows().len(), 1);
        // A rule changed on the record no longer hashes to what was recorded.
        let changed = vec![Note {
            text: notes[0].text.replace("{pii}", "{pi}"),
            ..notes[0].clone()
        }];
        assert!(Policies::from_notes(&changed)
            .unwrap_err()
            .contains("does not hash"));
        // A path written with backslashes is on the record as written, and reads back
        // to the same path.
        let rooted = held("policy W { deny flow {pii} to fs except [\"fs:C:\\\\srv\\\\out\"] }");
        let notes = rooted.notes();
        assert!(
            notes[0].text.contains("except [\"fs:C:\\\\srv\\\\out\"]"),
            "{}",
            notes[0].text
        );
        let again = Policies::from_notes(&notes).unwrap();
        assert_eq!(again.notes(), notes);
        assert_eq!(again.flow_paths(), ["C:\\srv\\out"]);
    }

    #[test]
    fn a_flow_rule_bears_on_an_entry_point_that_can_send_where_it_covers() {
        let policies = held(
            "policy P {\n  deny flow {pii} to model\n  deny flow to fs when principal.kind == \"agent\"\n  require model.usd <= 5\n}",
        );
        let row = |effects: &[&str]| -> BTreeSet<String> {
            effects.iter().map(ToString::to_string).collect()
        };
        let bears = |row: &BTreeSet<String>, facts: Option<&Facts>| -> Vec<Bears> {
            policies
                .bearing(row, facts)
                .into_iter()
                .map(|bearing| bearing.bears)
                .collect()
        };
        let sends = row(&["io.fs.write", "io.model"]);
        // With no run to judge by, a `when` depends on who is acting.
        assert_eq!(
            bears(&sends, None)[..2],
            [Bears::RefusesFlows, Bears::RefusesFlowsWhen]
        );
        assert_eq!(
            bears(&sends, Some(&acting("agent")))[..2],
            [Bears::RefusesFlows, Bears::RefusesFlows]
        );
        assert_eq!(
            bears(&sends, Some(&acting("human")))[..2],
            [Bears::RefusesFlows, Bears::DoesNotApply]
        );
        // An entry point that only reads sends nothing to a model or a file.
        assert_eq!(
            bears(&row(&["io.fs.read"]), None)[..2],
            [Bears::DoesNotApply, Bears::DoesNotApply]
        );
        // The rules are listed in the order written, and a flow rule knows its place.
        let flows = policies.flows();
        assert_eq!(
            flows.iter().map(|flow| flow.position).collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(!flows[0].conditional() && flows[1].conditional());
        assert_eq!(flows[0].text(), "deny flow {pii} to model");
        assert!(flows[1].applies(&acting("agent")) && !flows[1].applies(&acting("human")));
        // No flow rule refuses a run before it starts: it is held at the sinks.
        assert_eq!(policies.refuse_run(&acting("agent"), &sends).len(), 1);
    }
}

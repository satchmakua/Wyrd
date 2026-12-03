//! What `wyrd audit` says of a policy's flow rules (M34, ADR-0043): for each, the
//! labels it denies and the kind of sink it covers, the places the grants let the entry
//! point send to and whether the rule denies there, the calls where the checker sees a
//! declared label it denies arrive, and the labels it names that nothing here declares.
//!
//! As in the labels section (see [`crate::reach`]), two kinds of statement are kept
//! apart. What the checker sees rests on the labels a program declares, so it is
//! advice. What is said of places compares them as they are written. A run holds each
//! rule at every sink it covers, at the real path, for the principal acting then.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::{json, Value};
use wyrd_check::place::{Place, Sink};
use wyrd_check::policy::{Facts, FlowRule, Policies};
use wyrd_check::{LabelSurvey, SinkSite};
use wyrd_eval::labels::Rules;
use wyrd_eval::Grants;
use wyrd_syntax::ast::{Item, Module};

use crate::reach::{self, Standing, Target};

/// How a flow rule stands at a place the grants let a sink send to, by the places it
/// excepts as they are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Denies {
    /// No exception bears on the place: the rule denies the whole of it.
    Whole,
    /// An exception covers part of the place: the rule denies the rest.
    InPart,
    /// An exception names a path written another way: only a run, which resolves both,
    /// can say.
    Unresolved,
    /// An exception covers the whole place: the rule lets data go there.
    Nowhere,
}

impl Denies {
    /// The standing as the `denied` key of a report has it. The same four words say
    /// whether a label is cleared at a place.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Denies::Whole => "yes",
            Denies::InPart => "in-part",
            Denies::Unresolved => "unresolved",
            Denies::Nowhere => "no",
        }
    }

    /// A rule's exceptions cover a place as clearances do, and what they cover the rule
    /// does not deny.
    fn of(excepted: Standing) -> Denies {
        match excepted {
            Standing::Cleared => Denies::Nowhere,
            Standing::InPart => Denies::InPart,
            Standing::Unresolved => Denies::Unresolved,
            Standing::NotCleared => Denies::Whole,
        }
    }
}

/// A flow rule at one place the grants let a sink it covers send to.
struct At {
    target: Target,
    denies: Denies,
    /// The exceptions that bear on the place, as written.
    except: Vec<String>,
}

/// One flow rule, as an audit reads it.
pub(crate) struct FlowAudit {
    /// Its place among the rules an audit lists.
    pub(crate) position: usize,
    policy: String,
    rule: String,
    flow: FlowRule,
    /// Whether it applies for the run's principal: `None` for a rule with a `when` and
    /// no run to judge it by.
    applies: Option<bool>,
    /// The labels it names that no field, bound, declassification, or `--label` names.
    undeclared: Vec<String>,
    /// The calls in what the entry point reaches, to a sink it covers, where the checker
    /// sees a declared label it denies arrive, and those labels.
    seen: Vec<(SinkSite, Vec<String>)>,
    /// Under the grants given, each place a sink it covers can send to.
    places: Option<Vec<At>>,
}

/// A flow rule's parts, as data: the labels it denies (`null` for every label), the
/// kind of sink it covers (`null` for every kind), and the places it excepts.
pub(crate) fn parts(flow: &FlowRule) -> Value {
    json!({
        "labels": (!flow.labels.is_empty()).then_some(&flow.labels),
        "to": flow.to.map(Sink::word),
        "except": flow.except.iter().map(Place::written).collect::<Vec<_>>(),
    })
}

/// Every label the program's text or a `--label` names: what a value can carry here.
fn declared<'a>(survey: &'a LabelSurvey, rules: Option<&'a Rules>) -> BTreeSet<&'a str> {
    let fields = survey.fields.iter().flat_map(|field| &field.labels);
    let bounds = survey.bounds.iter().flat_map(|bound| &bound.labels);
    let kept = survey
        .declassifications
        .iter()
        .flat_map(|site| site.to.iter().flatten());
    let mut declared: BTreeSet<&str> = fields
        .chain(bounds)
        .chain(kept)
        .map(String::as_str)
        .collect();
    if let Some(rules) = rules {
        declared.extend(rules.sources.iter().map(|rule| &*rule.label));
    }
    declared
}

/// The kind of sink a call sends to, by its capability.
fn kind_of(sink: &SinkSite) -> Option<Sink> {
    Sink::ALL
        .into_iter()
        .find(|kind| kind.capability() == sink.capability)
}

impl FlowAudit {
    /// What an audit finds of each flow rule held, for the entry point that reaches
    /// `reached` and has the row `row`: in the order the rules are written.
    pub(crate) fn of(
        module: &Module,
        reached: &[&Item],
        row: &BTreeSet<String>,
        grants: Option<&Grants>,
        rules: Option<&Rules>,
        policies: &Policies,
        facts: Option<&Facts>,
    ) -> Vec<FlowAudit> {
        let held = policies.flows();
        if held.is_empty() {
            return Vec::new();
        }
        let survey = wyrd_check::label_survey(module);
        let declared = declared(&survey, rules);
        // What the entry point does not reach is not its audit's to report.
        let reaching: BTreeSet<&str> = reached.iter().filter_map(|item| item.name()).collect();
        let targets = grants.map(|grants| reach::targets(grants, row));
        held.iter()
            .map(|held| {
                let flow = held.flow;
                let seen = survey
                    .sinks
                    .iter()
                    .filter(|sink| reaching.contains(sink.definition.as_str()))
                    .filter(|sink| kind_of(sink).is_some_and(|kind| flow.covers(kind)))
                    .filter_map(|sink| {
                        let denied: Vec<String> = sink
                            .labels
                            .iter()
                            .filter(|label| flow.names(label))
                            .cloned()
                            .collect();
                        (!denied.is_empty()).then(|| (sink.clone(), denied))
                    })
                    .collect();
                let places = targets.as_ref().map(|targets| {
                    targets
                        .iter()
                        .filter(|target| flow.covers(target.kind()))
                        .map(|target| {
                            let (excepted, except) = reach::stands(
                                flow.except
                                    .iter()
                                    .map(|place| (reach::lies_at(place, target), place.written())),
                            );
                            At {
                                target: target.clone(),
                                denies: Denies::of(excepted),
                                except,
                            }
                        })
                        .collect()
                });
                FlowAudit {
                    position: held.position,
                    policy: held.policy.to_string(),
                    rule: held.text(),
                    flow: flow.clone(),
                    applies: if held.conditional() {
                        facts.map(|facts| held.applies(facts))
                    } else {
                        Some(true)
                    },
                    undeclared: flow
                        .labels
                        .iter()
                        .filter(|label| !declared.contains(label.as_str()))
                        .cloned()
                        .collect(),
                    seen,
                    places,
                }
            })
            .collect()
    }

    /// The policy the rule is in.
    pub(crate) fn policy(&self) -> &str {
        &self.policy
    }

    /// The rule, in canonical form.
    pub(crate) fn rule(&self) -> &str {
        &self.rule
    }

    /// How the rule denies `label` at `target`, and the exceptions that bear on it:
    /// `None` where it does not, for a label it does not name, a kind of sink it does
    /// not cover, a place it excepts whole, or a principal its `when` leaves out.
    pub(crate) fn denies(&self, label: &str, target: &Target) -> Option<(Denies, &[String])> {
        if self.applies == Some(false) || !self.flow.names(label) {
            return None;
        }
        let at = self
            .places
            .as_ref()?
            .iter()
            .find(|at| at.target == *target)?;
        (at.denies != Denies::Nowhere).then_some((at.denies, at.except.as_slice()))
    }

    /// The `flow` object of the rule's entry in `policies`, in `wyrd audit --json`: its
    /// parts; whether its `when` holds for the run's principal (`null` with no run to
    /// judge it by); the labels it names that nothing here declares; where the checker
    /// sees a label it denies arrive; and how it stands at each place granted, by its
    /// exceptions (`null` where no grant was given).
    pub(crate) fn json(&self, source: &str) -> Value {
        let mut value = parts(&self.flow);
        value["applies"] = json!(self.applies);
        value["undeclared"] = json!(self.undeclared);
        value["seen"] = self
            .seen
            .iter()
            .map(|(sink, labels)| {
                let mut seen = reach::sink_json(sink, source);
                seen["labels"] = json!(labels);
                seen
            })
            .collect::<Vec<_>>()
            .into();
        value["places"] = json!(self.places.as_ref().map(|places| {
            places
                .iter()
                .map(|at| {
                    json!({
                        "place": at.target.written(),
                        "denied": at.denies.key(),
                        "except": at.except,
                    })
                })
                .collect::<Vec<_>>()
        }));
        value
    }

    /// The rule's lines in the policies section of `wyrd audit`'s report, beneath how
    /// it bears.
    pub(crate) fn text(&self, out: &mut String, source: &str) {
        for label in &self.undeclared {
            let _ = writeln!(
                out,
                "      `{label}` is named by no field, bound, declassification, or `--label` here"
            );
        }
        // A rule its `when` leaves out for the run's principal denies nothing here.
        if self.applies == Some(false) {
            return;
        }
        if let Some(places) = &self.places {
            if places.is_empty() {
                let _ = writeln!(
                    out,
                    "      under the grants given, nothing lets the entry point send where it covers"
                );
            }
            for at in places {
                let place = at.target.written();
                let except = at.except.join(", ");
                let _ = match at.denies {
                    Denies::Whole => writeln!(out, "      {place}: denied"),
                    Denies::InPart => writeln!(out, "      {place}: denied, but for {except}"),
                    Denies::Unresolved => writeln!(
                        out,
                        "      {place}: it excepts {except}, written another way, so only a run, \
                         which resolves both, can say"
                    ),
                    Denies::Nowhere => writeln!(out, "      {place}: let go (it excepts {except})"),
                };
            }
        }
        for (sink, labels) in &self.seen {
            let at = sink.span.locate(source);
            let _ = writeln!(
                out,
                "      the checker sees `{}` arrive at {}.{} in {} {}:{}: a run that sends it \
                 where the rule denies is refused (W7006)",
                reach::set(labels),
                sink.capability,
                sink.operation,
                sink.definition,
                at.line,
                at.col
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_check::policy::{read, Fact};
    use wyrd_syntax::parse;

    const SOURCE: &str = "module m\n\n\
        struct Person { name: Str @ {pii}, team: Str @ {internal} }\n\n\
        fn summarize(model: Model, person: Person) -> Str uses { io.model } {\n    \
        model.complete(person.name)\n}\n\n\
        fn save(fs: Fs, person: Person) -> Str uses { io.fs.write } {\n    \
        fs.write(\"out/team.txt\", person.team)\n    \"saved\"\n}\n\n\
        fn main(fs: Fs, model: Model) -> Str uses { io.fs.write, io.model } {\n    \
        let person = Person { name: \"Ada\", team: \"tools\" }\n    \
        save(fs, person)\n    summarize(model, person)\n}\n";

    fn audits(policy: &str, grants: Option<&[&str]>, kind: Option<&str>) -> Vec<FlowAudit> {
        let parsed = parse(SOURCE);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        let read = read(policy);
        assert!(read.diagnostics.is_empty(), "{:#?}", read.diagnostics);
        let policies = Policies::new(read.policies).unwrap();
        let reached = crate::store::reachable(&parsed.module, "main");
        let row: BTreeSet<String> = ["io.fs.write", "io.model"]
            .iter()
            .map(ToString::to_string)
            .collect();
        let grants = grants.map(|grants| Grants::parse(grants).unwrap());
        let facts: Option<Facts> =
            kind.map(|kind| [("principal.kind", Fact::Text(kind.to_string()))].into());
        FlowAudit::of(
            &parsed.module,
            &reached,
            &row,
            grants.as_ref(),
            None,
            &policies,
            facts.as_ref(),
        )
    }

    const GRANTS: [&str; 2] = ["fs.write=out", "model=anthropic/claude-opus-5-5"];

    #[test]
    fn a_rule_is_read_against_the_places_granted_and_what_the_checker_sees() {
        let found = audits(
            "policy P {\n  require model.usd <= 5\n  deny flow {pii, pi} to model\n  \
             deny flow {internal} except [\"fs:out/team.txt\", \"fs:../out\"]\n}",
            Some(&GRANTS),
            Some("human"),
        );
        let [models, files] = &found[..] else {
            panic!("two flow rules, found {}", found.len());
        };
        // Its place among all the rules, the `require` before it counted.
        assert_eq!((models.position, files.position), (1, 2));
        assert_eq!(models.rule(), "deny flow {pi, pii} to model");
        assert_eq!(models.undeclared, ["pi"]);
        assert!(files.undeclared.is_empty());
        // The call that sends a name to a model, and no other.
        let seen: Vec<(&str, &[String])> = models
            .seen
            .iter()
            .map(|(sink, labels)| (sink.definition.as_str(), labels.as_slice()))
            .collect();
        assert_eq!(seen, [("summarize", &["pii".to_string()][..])]);
        assert_eq!(files.seen[0].0.definition, "save");
        // A rule to models covers no file; one to every sink covers both places.
        let stands = |audit: &FlowAudit| -> Vec<(String, &'static str)> {
            audit
                .places
                .as_ref()
                .unwrap()
                .iter()
                .map(|at| (at.target.written(), at.denies.key()))
                .collect()
        };
        assert_eq!(
            stands(models),
            [("model:anthropic/claude-opus-5-5".to_string(), "yes")]
        );
        assert_eq!(
            stands(files),
            [
                ("fs:out".to_string(), "in-part"),
                ("model:anthropic/claude-opus-5-5".to_string(), "yes"),
            ]
        );
        let out = Target::Fs("out".to_string());
        let model = Target::Model("anthropic/claude-opus-5-5".to_string());
        assert_eq!(models.denies("pii", &model).unwrap().0, Denies::Whole);
        assert!(models.denies("internal", &model).is_none());
        assert!(models.denies("pii", &out).is_none());
        let (denies, except) = files.denies("internal", &out).unwrap();
        assert_eq!(denies, Denies::InPart);
        assert_eq!(except, ["fs:out/team.txt"]);
    }

    #[test]
    fn an_exception_that_covers_a_place_lets_data_go_there() {
        let found = audits(
            "policy P { deny flow {internal} to fs except [\"fs:.\"] }",
            Some(&GRANTS),
            Some("human"),
        );
        let out = Target::Fs("out".to_string());
        assert_eq!(found[0].places.as_ref().unwrap()[0].denies, Denies::Nowhere);
        assert!(found[0].denies("internal", &out).is_none());
        // Written another way, only a run can say.
        let found = audits(
            "policy P { deny flow {internal} to fs except [\"fs:../work/out\"] }",
            Some(&GRANTS),
            Some("human"),
        );
        assert_eq!(
            found[0].denies("internal", &out).unwrap().0,
            Denies::Unresolved
        );
    }

    #[test]
    fn a_when_is_judged_for_the_runs_principal_where_one_is_given() {
        let rule = "policy P { deny flow {pii} to model when principal.kind == \"agent\" }";
        let model = Target::Model("anthropic/claude-opus-5-5".to_string());
        let agent = audits(rule, Some(&GRANTS), Some("agent"));
        assert_eq!(agent[0].applies, Some(true));
        assert!(agent[0].denies("pii", &model).is_some());
        let human = audits(rule, Some(&GRANTS), Some("human"));
        assert_eq!(human[0].applies, Some(false));
        assert!(human[0].denies("pii", &model).is_none());
        // With no run to judge by, it is not decided, and no place is listed.
        let none = audits(rule, None, None);
        assert_eq!(none[0].applies, None);
        assert!(none[0].places.is_none());
        assert_eq!(none[0].json(SOURCE)["places"], Value::Null);
        assert_eq!(none[0].json(SOURCE)["seen"][0]["operation"], "complete");
        // No flow rule, nothing found.
        assert!(audits("policy P { require model.usd <= 5 }", None, None).is_empty());
    }
}

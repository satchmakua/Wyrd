//! What `wyrd audit` says of labels (§11.3, M33, ADR-0042): the fields that declare
//! them, the bounds signatures state, each declassification, each call in what the
//! entry point reaches that sends data out of a run, with the declared labels the
//! checker sees arriving there, and, under the flags given, the places the grants let a
//! sink send to and whether each label is cleared for each.
//!
//! Two kinds of statement are made here, and they are kept apart. What the checker
//! *sees* is advice: it rests on the labels a program declares, and a label the
//! operator puts on a source is on values it cannot follow. What the *flags* say is
//! what a run holds: it refuses a label at a place no `--clear` covers. An audit reads
//! no path, so it compares places as they are written, and says so where that cannot
//! settle it: a run resolves each to where it really is.
//!
//! A policy's flow rules are a third (M34, ADR-0043): what no clearance lets go. Where
//! one denies a label at a place, the place says so, and offers no flag: see
//! [`crate::flows`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{json, Value};
use wyrd_check::place::Sink;
use wyrd_check::{prelude, LabelSurvey, SinkSite};
use wyrd_eval::labels::{Place, Rule, Rules};
use wyrd_eval::{Grants, NetGrant};
use wyrd_syntax::ast::{Item, Module};
use wyrd_syntax::Span;

use crate::flows::{Denies, FlowAudit};

/// A place the grants let a sink send to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// Files at or beneath a path granted for writing.
    Fs(String),
    /// A granted host.
    Net(String),
    /// Every host: `net=*`.
    AnyHost,
    /// A granted model, `provider/id`.
    Model(String),
}

impl Target {
    /// The place as `--clear` writes one. Every host is `net:*`, which no flag takes.
    pub(crate) fn written(&self) -> String {
        match self {
            Target::Fs(path) => format!("fs:{path}"),
            Target::Net(host) => format!("net:{host}"),
            Target::AnyHost => "net:*".to_string(),
            Target::Model(id) => format!("model:{id}"),
        }
    }

    /// The flag that clears `label` for the whole of it.
    fn clearing(&self, label: &str) -> String {
        match self {
            // No one flag clears every host.
            Target::AnyHost => format!("--clear {label}=net:<host>"),
            other => format!("--clear {label}={}", other.written()),
        }
    }

    /// The kind of sink that sends to it.
    pub(crate) fn kind(&self) -> Sink {
        match self {
            Target::Fs(_) => Sink::Fs,
            Target::Net(_) | Target::AnyHost => Sink::Net,
            Target::Model(_) => Sink::Model,
        }
    }
}

/// How a label stands at a place, by the flags as they are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    /// A `--clear` covers the whole place.
    Cleared,
    /// A `--clear` covers part of it, and the rest is not cleared.
    InPart,
    /// A `--clear` names the label at a path written another way: only a run, which
    /// resolves both, can say.
    Unresolved,
    /// No `--clear` names the label there.
    NotCleared,
}

impl Standing {
    fn key(self) -> &'static str {
        match self {
            Standing::Cleared => "yes",
            Standing::InPart => "in-part",
            Standing::Unresolved => "unresolved",
            Standing::NotCleared => "no",
        }
    }
}

/// One label at one place: how it stands, the `--clear` flags that bear on it, and the
/// flow rules that deny it there.
struct At {
    target: Target,
    standing: Standing,
    by: Vec<String>,
    denied: Vec<Denial>,
}

/// A flow rule that denies a label at a place (M34): which rule, how much of the place,
/// and the places it excepts that bear on it.
struct Denial {
    policy: String,
    rule: String,
    denies: Denies,
    except: Vec<String>,
}

impl At {
    /// Whether a policy denies the label in the whole of the place, so that no flag
    /// lets it go there.
    fn denied_whole(&self) -> bool {
        self.denied
            .iter()
            .any(|denial| denial.denies == Denies::Whole)
    }
}

/// One label: where the program declares it, what the flags say of it, and where the
/// checker sees it go.
struct Reach {
    label: String,
    /// The fields that declare it, as `Record.field`.
    fields: Vec<String>,
    /// The bounds that admit it: the definition, and the parameter or `None` for the
    /// result.
    bounds: Vec<(String, Option<String>)>,
    /// The `--label` rules that put it on what a source answers, as written.
    sources: Vec<String>,
    /// The `--clear` rules that name it, as written.
    clears: Vec<String>,
    /// Whether the program text names it at all: only then can the checker see it.
    declared: bool,
    /// Whether the grants let the run take it off, where grants were given.
    declassify: Option<bool>,
    /// The sinks, by their place in `sinks`, where the checker sees it arrive.
    arrives: Vec<usize>,
    places: Vec<At>,
}

/// What an audit found of labels.
pub(crate) struct LabelAudit {
    survey: LabelSurvey,
    /// The places the grants let a sink the entry point can reach send to. `None`
    /// where no grant was given.
    targets: Option<Vec<Target>>,
    /// The `--label` and `--clear` flags, as written.
    flags: (Vec<String>, Vec<String>),
    reach: Vec<Reach>,
}

/// Whether the row lets the entry point perform an operation of `capability` that
/// sends data out of a run.
fn sends(row: &BTreeSet<String>, capability: &str) -> bool {
    prelude::SINKS
        .iter()
        .filter(|(of, _)| *of == capability)
        .any(|(of, operation)| {
            prelude::capability(of)
                .and_then(|known| known.operations.iter().find(|op| op.name == *operation))
                .is_some_and(|op| row.contains(op.effect))
        })
}

/// The places the grants let a sink send to, of the kinds the row can perform.
pub(crate) fn targets(grants: &Grants, row: &BTreeSet<String>) -> Vec<Target> {
    let mut found = Vec::new();
    if sends(row, "Fs") {
        for grant in grants.fs.iter().filter(|grant| grant.write) {
            found.push(Target::Fs(grant.path.clone()));
        }
    }
    if sends(row, "Net") {
        match &grants.net {
            Some(NetGrant::Any) => found.push(Target::AnyHost),
            Some(NetGrant::Hosts(hosts)) => {
                // A grant may name a port; a clearance names the host alone.
                let hosts: BTreeSet<&str> = hosts
                    .iter()
                    .map(|host| host.split_once(':').map_or(host.as_str(), |(name, _)| name))
                    .collect();
                found.extend(hosts.into_iter().map(|host| Target::Net(host.to_string())));
            }
            None => {}
        }
    }
    if sends(row, "Model") {
        found.extend(grants.models.iter().cloned().map(Target::Model));
    }
    found
}

/// How one path lies against another, as both are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lies {
    /// The second is at or beneath the first.
    Covers,
    /// The first is beneath the second.
    Within,
    /// Neither holds the other.
    Apart,
    /// The two cannot be compared as written.
    Unknown,
}

/// A path as written, in parts: whether it starts at a root, and its components.
/// `None` where it goes up through `..`, which only resolving it can follow.
fn parts(path: &str) -> Option<(bool, Vec<&str>)> {
    let rooted = path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':');
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            other => parts.push(other),
        }
    }
    Some((rooted, parts))
}

fn lies_by(clear: &[&str], granted: &[&str], same: fn(&str, &str) -> bool) -> Lies {
    let shared = clear.len().min(granted.len());
    if !clear[..shared]
        .iter()
        .zip(&granted[..shared])
        .all(|(a, b)| same(a, b))
    {
        Lies::Apart
    } else if clear.len() <= granted.len() {
        Lies::Covers
    } else {
        Lies::Within
    }
}

/// How the path a `--clear` names lies against a granted one. Two paths that differ
/// only in case are the same file on some systems and not on others, so they are not
/// compared; nor are a rooted path and one that is not.
fn lies(clear: &str, granted: &str) -> Lies {
    let (Some((clear_rooted, clear)), Some((granted_rooted, granted))) =
        (parts(clear), parts(granted))
    else {
        return Lies::Unknown;
    };
    if clear_rooted != granted_rooted {
        return Lies::Unknown;
    }
    let exact = lies_by(&clear, &granted, |a, b| a == b);
    let loose = lies_by(&clear, &granted, str::eq_ignore_ascii_case);
    if exact == loose {
        exact
    } else {
        Lies::Unknown
    }
}

fn flag(rule: &Rule) -> String {
    format!("--clear {}", rule.written())
}

/// How a place, as a flag or a flow rule writes it, lies against one the grants let a
/// sink send to.
pub(crate) fn lies_at(place: &Place, target: &Target) -> Lies {
    match (place, target) {
        (Place::Fs(path), Target::Fs(granted)) => lies(path, granted),
        (Place::Net(host), Target::Net(granted)) if host.eq_ignore_ascii_case(granted) => {
            Lies::Covers
        }
        // One host of all the hosts the grant allows.
        (Place::Net(_), Target::AnyHost) => Lies::Within,
        (Place::Model(id), Target::Model(granted)) if id == granted => Lies::Covers,
        _ => Lies::Apart,
    }
}

/// How a place stands under what lies over it, each with the words that name it: covered
/// whole by one, else in part, else by one written another way, else by none; and the
/// ones that say so. A clearance covers a place this way, and so does a flow rule's
/// exception.
pub(crate) fn stands(lying: impl Iterator<Item = (Lies, String)>) -> (Standing, Vec<String>) {
    let (mut whole, mut part, mut unknown) = (Vec::new(), Vec::new(), Vec::new());
    for (lies, named) in lying {
        match lies {
            Lies::Covers => whole.push(named),
            Lies::Within => part.push(named),
            Lies::Unknown => unknown.push(named),
            Lies::Apart => {}
        }
    }
    if !whole.is_empty() {
        (Standing::Cleared, whole)
    } else if !part.is_empty() {
        (Standing::InPart, part)
    } else if !unknown.is_empty() {
        (Standing::Unresolved, unknown)
    } else {
        (Standing::NotCleared, Vec::new())
    }
}

/// How `label` stands at `target` under the `--clear` flags given.
fn standing(label: &str, target: &Target, clearances: &[Rule]) -> At {
    let (standing, by) = stands(
        clearances
            .iter()
            .filter(|rule| &*rule.label == label)
            .map(|rule| (lies_at(&rule.place, target), flag(rule))),
    );
    At {
        target: target.clone(),
        standing,
        by,
        denied: Vec::new(),
    }
}

/// Whether `span` is inside one of `items`.
fn within(span: Span, items: &[&Item]) -> bool {
    items.iter().any(|item| {
        let holder = item.span();
        holder.start <= span.start && span.end <= holder.end
    })
}

/// A bound as a line names it: a definition's parameter, by name, or its result.
fn bound_name(definition: &str, parameter: Option<&str>) -> String {
    match parameter {
        Some(parameter) => format!("{definition}'s parameter `{parameter}`"),
        None => format!("{definition}'s result"),
    }
}

/// A call that sends data out, as the `labels` object names one: where it is, and what
/// it is a call of.
pub(crate) fn sink_json(sink: &SinkSite, source: &str) -> Value {
    let at = sink.span.locate(source);
    json!({
        "definition": sink.definition,
        "capability": sink.capability,
        "operation": sink.operation,
        "line": at.line,
        "column": at.col,
    })
}

/// `{a, b}`, as a program writes a set of labels.
pub(crate) fn set(labels: &[String]) -> String {
    format!("{{{}}}", labels.join(", "))
}

impl LabelAudit {
    /// What an audit of the entry point that reaches `reached`, with the row `row`,
    /// finds of labels: `None` where the module says nothing of them and no flag names
    /// one, so that an audit of such a module is what it was.
    pub(crate) fn of(
        module: &Module,
        reached: &[&Item],
        row: &BTreeSet<String>,
        grants: Option<&Grants>,
        rules: Option<&Rules>,
        flows: &[FlowAudit],
    ) -> Option<LabelAudit> {
        let mut survey = wyrd_check::label_survey(module);
        let flagged = rules.is_some_and(|rules| !rules.is_empty());
        let says = !survey.fields.is_empty()
            || !survey.bounds.is_empty()
            || !survey.declassifications.is_empty();
        if !says && !flagged {
            return None;
        }
        // What the entry point does not reach is not its audit's to report.
        let names: BTreeSet<&str> = reached.iter().filter_map(|item| item.name()).collect();
        survey
            .sinks
            .retain(|sink| names.contains(sink.definition.as_str()));
        survey
            .declassifications
            .retain(|site| names.contains(site.definition.as_str()));
        survey
            .advisories
            .retain(|advice| within(advice.span, reached));
        let targets = grants.map(|grants| targets(grants, row));
        let none = Rules::default();
        let rules = rules.unwrap_or(&none);
        let mut reach = Self::reach(&survey, grants, targets.as_deref(), rules);
        // The flow rules that deny each label at each place (M34): none, with no policy.
        for reach in &mut reach {
            for at in &mut reach.places {
                at.denied = flows
                    .iter()
                    .filter_map(|flow| {
                        let (denies, except) = flow.denies(&reach.label, &at.target)?;
                        Some(Denial {
                            policy: flow.policy().to_string(),
                            rule: flow.rule().to_string(),
                            denies,
                            except: except.to_vec(),
                        })
                    })
                    .collect();
            }
        }
        Some(LabelAudit {
            survey,
            targets,
            flags: (rules.sources_written(), rules.clearances_written()),
            reach,
        })
    }

    /// Each label the program or a flag names, in name order.
    fn reach(
        survey: &LabelSurvey,
        grants: Option<&Grants>,
        targets: Option<&[Target]>,
        rules: &Rules,
    ) -> Vec<Reach> {
        // Where the program text names each label.
        type Named = (Vec<String>, Vec<(String, Option<String>)>);
        let mut named: BTreeMap<&str, Named> = BTreeMap::new();
        for field in &survey.fields {
            for label in &field.labels {
                let entry = named.entry(label).or_default();
                entry.0.push(format!("{}.{}", field.record, field.field));
            }
        }
        for bound in &survey.bounds {
            for label in &bound.labels {
                let entry = named.entry(label).or_default();
                entry
                    .1
                    .push((bound.definition.clone(), bound.parameter.clone()));
            }
        }
        for site in &survey.declassifications {
            for label in site.to.iter().flatten() {
                named.entry(label).or_default();
            }
        }
        let mut all: BTreeSet<&str> = named.keys().copied().collect();
        all.extend(rules.sources.iter().map(|rule| &*rule.label));
        all.extend(rules.clearances.iter().map(|rule| &*rule.label));
        all.into_iter()
            .map(|label| {
                let (fields, bounds) = named.get(label).cloned().unwrap_or_default();
                let of = |rules: &[Rule]| -> Vec<String> {
                    rules
                        .iter()
                        .filter(|rule| &*rule.label == label)
                        .map(Rule::written)
                        .collect()
                };
                Reach {
                    label: label.to_string(),
                    fields,
                    bounds,
                    sources: of(&rules.sources),
                    clears: of(&rules.clearances),
                    declared: named.contains_key(label),
                    declassify: grants.map(|grants| grants.declassify.contains(label)),
                    arrives: survey
                        .sinks
                        .iter()
                        .enumerate()
                        .filter(|(_, sink)| sink.labels.iter().any(|seen| seen == label))
                        .map(|(index, _)| index)
                        .collect(),
                    places: targets
                        .unwrap_or_default()
                        .iter()
                        .map(|target| standing(label, target, &rules.clearances))
                        .collect(),
                }
            })
            .collect()
    }

    /// Each label, as `by_label` of the `labels` object has it.
    fn by_label(&self, source: &str) -> Vec<Value> {
        self.reach
            .iter()
            .map(|reach| {
                let bounds: Vec<Value> = reach
                    .bounds
                    .iter()
                    .map(|(definition, parameter)| {
                        json!({ "definition": definition, "parameter": parameter })
                    })
                    .collect();
                // A label no program text names is on values the checker cannot follow:
                // there is nothing to list, which is not the same as none.
                let arrives: Option<Vec<Value>> = reach.declared.then(|| {
                    reach
                        .arrives
                        .iter()
                        .map(|&index| sink_json(&self.survey.sinks[index], source))
                        .collect()
                });
                let places: Vec<Value> = reach
                    .places
                    .iter()
                    .map(|at| {
                        // No flag is offered where a policy denies the label: none would
                        // let it go.
                        let flag = (at.standing != Standing::Cleared && !at.denied_whole())
                            .then(|| at.target.clearing(&reach.label));
                        let mut place = json!({
                            "place": at.target.written(),
                            "cleared": at.standing.key(),
                            "by": at.by,
                            "flag": flag,
                        });
                        // There only where a flow rule denies the label at the place, so
                        // the audit of a run held to none is what it was.
                        if !at.denied.is_empty() {
                            place["denied_by"] = at
                                .denied
                                .iter()
                                .map(|denial| {
                                    json!({
                                        "policy": denial.policy,
                                        "rule": denial.rule,
                                        "denied": denial.denies.key(),
                                        "except": denial.except,
                                    })
                                })
                                .collect::<Vec<_>>()
                                .into();
                        }
                        place
                    })
                    .collect();
                json!({
                    "label": reach.label,
                    "fields": reach.fields,
                    "bounds": bounds,
                    "sources": reach.sources,
                    "clears": reach.clears,
                    "declassify_granted": reach.declassify,
                    "arrives": arrives,
                    "places": places,
                })
            })
            .collect()
    }

    /// The `labels` object of `wyrd audit --json`.
    pub(crate) fn json(&self, source: &str) -> Value {
        let at = |span: Span| {
            let at = span.locate(source);
            (at.line, at.col)
        };
        let fields: Vec<Value> = self
            .survey
            .fields
            .iter()
            .map(|field| {
                let (line, column) = at(field.span);
                json!({
                    "record": field.record,
                    "field": field.field,
                    "labels": field.labels,
                    "line": line,
                    "column": column,
                })
            })
            .collect();
        let bounds: Vec<Value> = self
            .survey
            .bounds
            .iter()
            .map(|bound| {
                let (line, column) = at(bound.span);
                json!({
                    "definition": bound.definition,
                    "parameter": bound.parameter,
                    "labels": bound.labels,
                    "line": line,
                    "column": column,
                })
            })
            .collect();
        let declassifications: Vec<Value> = self
            .survey
            .declassifications
            .iter()
            .map(|site| {
                let (line, column) = at(site.span);
                json!({
                    "definition": site.definition,
                    "to": site.to,
                    "line": line,
                    "column": column,
                })
            })
            .collect();
        let sinks: Vec<Value> = self
            .survey
            .sinks
            .iter()
            .map(|site| {
                let mut value = sink_json(site, source);
                value["labels"] = json!(site.labels);
                value
            })
            .collect();
        let by_label = self.by_label(source);
        json!({
            "rests_on": "declared labels, and places as written: a run holds every sink, at the real path",
            "fields": fields,
            "bounds": bounds,
            "declassifications": declassifications,
            "sinks": sinks,
            "advisories": self.survey.advisories,
            "flags": { "label": self.flags.0, "clear": self.flags.1 },
            "places": self.targets.as_ref().map(|targets| {
                targets.iter().map(Target::written).collect::<Vec<_>>()
            }),
            "by_label": by_label,
        })
    }

    /// The labels section of `wyrd audit`'s report.
    pub(crate) fn text(&self, out: &mut String, source: &str) {
        let at = |span: Span| {
            let at = span.locate(source);
            format!("{}:{}", at.line, at.col)
        };
        let _ = writeln!(
            out,
            "\nlabels (§11.3): what is declared, and where the checker sees it go"
        );
        for field in &self.survey.fields {
            let _ = writeln!(
                out,
                "  field      {}.{} @ {}",
                field.record,
                field.field,
                set(&field.labels)
            );
        }
        for bound in &self.survey.bounds {
            let _ = writeln!(
                out,
                "  bound      {} @ {}",
                bound_name(&bound.definition, bound.parameter.as_deref()),
                set(&bound.labels)
            );
        }
        for site in &self.survey.declassifications {
            let keeps = site
                .to
                .as_ref()
                .map_or_else(|| "what the run works out".to_string(), |to| set(to));
            let _ = writeln!(
                out,
                "  declassify {} {}, keeping {keeps}",
                site.definition,
                at(site.span)
            );
        }
        for sink in &self.survey.sinks {
            let seen = if sink.labels.is_empty() {
                "no declared label seen arriving".to_string()
            } else {
                format!("`{}` seen arriving", set(&sink.labels))
            };
            let _ = writeln!(
                out,
                "  sink       {} {} {}.{}: {seen}",
                sink.definition,
                at(sink.span),
                sink.capability,
                sink.operation
            );
        }
        if self.survey.sinks.is_empty() {
            let _ = writeln!(
                out,
                "  sink       none the checker knows of in what it reaches"
            );
        }
        if !self.survey.advisories.is_empty() {
            let _ = writeln!(
                out,
                "  advice     W8004 at {}: a declared label passes a bound there, so what \
                 is seen beyond that bound leaves it out; `wyrd check` gives the repair",
                crate::count(self.survey.advisories.len(), "place")
            );
        }
        self.flags_text(out);
        let _ = writeln!(
            out,
            "  this rests on declared labels, and on places as written: a run holds every \
             sink, at the real path"
        );
    }

    fn flags_text(&self, out: &mut String) {
        let _ = writeln!(out, "  under the flags given");
        let sends = match &self.targets {
            None => "nowhere: no grant was given, and nothing is granted by default".to_string(),
            Some(targets) if targets.is_empty() => {
                "nowhere: nothing granted lets it write a file, make a request, or call a model"
                    .to_string()
            }
            Some(targets) => targets
                .iter()
                .map(Target::written)
                .collect::<Vec<_>>()
                .join(", "),
        };
        let _ = writeln!(out, "    sends to   {sends}");
        for reach in &self.reach {
            for (i, line) in Self::label_lines(reach, &self.survey.sinks)
                .iter()
                .enumerate()
            {
                let name = if i == 0 { reach.label.as_str() } else { "" };
                let _ = writeln!(out, "    {name:<10} {line}");
            }
        }
    }

    /// What is said of one label, a line at a time.
    fn label_lines(reach: &Reach, sinks: &[SinkSite]) -> Vec<String> {
        let mut lines = Vec::new();
        if !reach.fields.is_empty() {
            lines.push(format!("declared on {}", reach.fields.join(", ")));
        }
        if !reach.bounds.is_empty() {
            let bounds: Vec<String> = reach
                .bounds
                .iter()
                .map(|(definition, parameter)| bound_name(definition, parameter.as_deref()))
                .collect();
            lines.push(format!("admitted by {}", bounds.join(", ")));
        }
        for source in &reach.sources {
            lines.push(format!(
                "on what a source answers (`--label {source}`): the checker cannot follow \
                 it, so take it to reach every sink"
            ));
        }
        if !reach.declared && reach.sources.is_empty() {
            lines.push(
                "named by no field, bound, or `--label`: nothing here carries it".to_string(),
            );
        }
        if reach.declared {
            let seen: Vec<String> = reach
                .arrives
                .iter()
                .map(|&index| {
                    let sink = &sinks[index];
                    format!(
                        "{}.{} in {}",
                        sink.capability, sink.operation, sink.definition
                    )
                })
                .collect();
            lines.push(if seen.is_empty() {
                "seen arriving at no sink".to_string()
            } else {
                format!("seen arriving at {}", seen.join(", "))
            });
        }
        if reach.declassify == Some(true) {
            lines.push(format!(
                "may be taken off (`--grant declassify={}`)",
                reach.label
            ));
        }
        for at in &reach.places {
            let place = at.target.written();
            let by = at
                .by
                .iter()
                .map(|flag| format!("`{flag}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let clearing = at.target.clearing(&reach.label);
            lines.push(match at.standing {
                Standing::Cleared => format!("{place}: cleared ({by})"),
                Standing::InPart => format!(
                    "{place}: cleared in part ({by}); elsewhere there a run refuses it (W8001)"
                ),
                Standing::Unresolved => format!(
                    "{place}: {by} is written another way, so only a run, which resolves \
                     both, can say"
                ),
                // No flag is offered where a policy denies it: none would let it go.
                Standing::NotCleared if at.denied_whole() => format!("{place}: not cleared"),
                Standing::NotCleared => format!(
                    "{place}: not cleared, so a run refuses it there (W8001); `{clearing}` \
                     clears it"
                ),
            });
            lines.extend(at.denied.iter().map(|denial| denial.line(&place)));
        }
        lines
    }
}

impl Denial {
    /// What an audit says of a label a flow rule denies at `place`.
    fn line(&self, place: &str) -> String {
        let named = format!("policy `{}` (`{}`)", self.policy, self.rule);
        let except = self.except.join(", ");
        match self.denies {
            Denies::Whole => format!(
                "{place}: denied by {named}: no clearance lets it go there, and a run refuses \
                 it (W7006)"
            ),
            Denies::InPart => format!(
                "{place}: denied by {named}, but for {except}: elsewhere there no clearance \
                 lets it go (W7006)"
            ),
            Denies::Unresolved => format!(
                "{place}: {named} excepts {except}, written another way, so only a run, which \
                 resolves both, can say whether it denies it there"
            ),
            Denies::Nowhere => format!("{place}: let go by {named}, which excepts {except}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clearance_covers_what_is_at_or_beneath_it_as_written() {
        assert_eq!(lies("out", "out"), Lies::Covers);
        assert_eq!(lies("out", "out/reports"), Lies::Covers);
        assert_eq!(lies("./out/", "out\\reports"), Lies::Covers);
        assert_eq!(lies(".", "out"), Lies::Covers);
        assert_eq!(lies("out/names.txt", "out"), Lies::Within);
        assert_eq!(lies("out", "."), Lies::Within);
        assert_eq!(lies("out", "outer"), Lies::Apart);
        assert_eq!(lies("data", "out"), Lies::Apart);
        // What only resolving a path can settle is not guessed at.
        assert_eq!(lies("../out", "out"), Lies::Unknown);
        assert_eq!(lies("/srv/out", "out"), Lies::Unknown);
        assert_eq!(lies("C:\\srv\\out", "out"), Lies::Unknown);
        assert_eq!(lies("Out", "out"), Lies::Unknown);
        assert_eq!(lies("C:\\srv", "C:\\srv\\out"), Lies::Covers);
    }

    #[test]
    fn a_label_stands_at_a_place_by_the_clearances_that_name_it() {
        let rules = Rules::parse(
            &[],
            &[
                "internal=fs:out/names.txt".to_string(),
                "pii=fs:out".to_string(),
                "pii=net:api.example.com".to_string(),
                "internal=model:anthropic/claude-opus-5-5".to_string(),
            ],
        )
        .unwrap();
        let stands = |label: &str, target: Target| {
            let at = standing(label, &target, &rules.clearances);
            (at.standing, at.by)
        };
        let out = || Target::Fs("out".to_string());
        assert_eq!(
            stands("pii", out()),
            (Standing::Cleared, vec!["--clear pii=fs:out".to_string()])
        );
        assert_eq!(
            stands("internal", out()),
            (
                Standing::InPart,
                vec!["--clear internal=fs:out/names.txt".to_string()]
            )
        );
        assert_eq!(stands("secret", out()), (Standing::NotCleared, Vec::new()));
        assert_eq!(
            stands("pii", Target::Net("API.example.com".to_string())).0,
            Standing::Cleared
        );
        assert_eq!(
            stands("pii", Target::Net("example.com".to_string())).0,
            Standing::NotCleared
        );
        // One host cleared, of every host granted.
        assert_eq!(stands("pii", Target::AnyHost).0, Standing::InPart);
        assert_eq!(
            stands(
                "internal",
                Target::Model("anthropic/claude-opus-5-5".to_string())
            )
            .0,
            Standing::Cleared
        );
        assert_eq!(Target::AnyHost.clearing("pii"), "--clear pii=net:<host>");
        assert_eq!(out().clearing("pii"), "--clear pii=fs:out");
    }

    #[test]
    fn the_places_are_those_the_row_can_send_to_and_the_grants_allow() {
        let grants = Grants::parse(&[
            "fs.read=data",
            "fs.write=out",
            "net=api.example.com:8443",
            "model=anthropic/claude-opus-5-5",
        ])
        .unwrap();
        let row = |effects: &[&str]| -> BTreeSet<String> {
            effects.iter().map(ToString::to_string).collect()
        };
        // A row that only reads sends nothing anywhere.
        assert!(targets(&grants, &row(&["io.fs.read"])).is_empty());
        assert_eq!(
            targets(&grants, &row(&["io.fs.write", "io.net", "io.model"])),
            [
                Target::Fs("out".to_string()),
                Target::Net("api.example.com".to_string()),
                Target::Model("anthropic/claude-opus-5-5".to_string()),
            ]
        );
        let any = Grants::parse(&["net=*"]).unwrap();
        assert_eq!(targets(&any, &row(&["io.net"])), [Target::AnyHost]);
    }
}

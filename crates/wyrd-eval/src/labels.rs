//! Labels on values (§11.3, M31, ADR-0036).
//!
//! A value may carry a set of labels: names that say what kind of data it is, such as
//! `internal` or `pii`. A struct field declared `@ {internal}` gives them to whatever is
//! stored in it, and the operator gives them to what a source answers
//! (`--label pii=fs:data/people`). Computing joins them and moving keeps them. Every
//! operation that sends data out of a run holds them to the operator's clearances
//! (`--clear pii=net:crm.example.com`), and nothing is cleared by default.
//!
//! What this defends against is mistakes and drift, not a malicious implementation. The
//! property is explicit secrecy, not noninterference: a branch taken on labeled data,
//! or how many times a loop ran, carries no label (§11.3).
//!
//! Only a labeled value is wrapped ([`Value::Labeled`]), and never twice. A run with no
//! labels has no wrapper anywhere in it, so it pays nothing but the test of one flag.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use wyrd_check::prelude::Receiver;

use crate::value::Value;

/// A set of labels, in name order and without repeats. Empty for a value that has none.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Labels(Option<Arc<BTreeSet<Arc<str>>>>);

impl Labels {
    /// The labels named.
    #[must_use]
    pub fn of<S: Into<Arc<str>>>(names: impl IntoIterator<Item = S>) -> Labels {
        Labels::from_set(names.into_iter().map(Into::into).collect())
    }

    fn from_set(set: BTreeSet<Arc<str>>) -> Labels {
        if set.is_empty() {
            Labels(None)
        } else {
            Labels(Some(Arc::new(set)))
        }
    }

    /// Whether it carries no label.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|set| set.is_empty())
    }

    /// The names, in order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().flat_map(|set| set.iter().map(|name| &**name))
    }

    /// Whether it carries the label `name`.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0.as_ref().is_some_and(|set| set.contains(name))
    }

    /// Both sets of labels: what a value computed from two values carries.
    #[must_use]
    pub fn join(&self, other: &Labels) -> Labels {
        match (&self.0, &other.0) {
            (None, _) => other.clone(),
            (_, None) => self.clone(),
            (Some(a), Some(b)) if b.is_subset(a) => self.clone(),
            (Some(a), Some(b)) if a.is_subset(b) => other.clone(),
            (Some(a), Some(b)) => Labels::from_set(a.union(b).cloned().collect()),
        }
    }

    /// Add `other` to these.
    pub fn add(&mut self, other: &Labels) {
        if !other.is_empty() {
            *self = self.join(other);
        }
    }

    /// The names, as text.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.iter().map(str::to_string).collect()
    }
}

/// Written as a program declares them: `{internal, pii}`.
impl fmt::Display for Labels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("{")?;
        for (i, name) in self.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            f.write_str(name)?;
        }
        f.write_str("}")
    }
}

/// The `--json` shape: the names, as a list.
impl Serialize for Labels {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        for name in self.iter() {
            seq.serialize_element(name)?;
        }
        seq.end()
    }
}

impl Value {
    /// The value with `labels` added. A labeled value gains them in its own wrapper, so
    /// no value is ever wrapped twice.
    #[must_use]
    #[inline]
    pub fn labeled(self, labels: &Labels) -> Value {
        if labels.is_empty() {
            return self;
        }
        match self {
            Value::Labeled { labels: own, value } => Value::Labeled {
                labels: own.join(labels),
                value,
            },
            plain => Value::Labeled {
                labels: labels.clone(),
                value: Arc::new(plain),
            },
        }
    }

    /// The value beneath its labels, and its own labels: those on it, not inside it.
    #[must_use]
    #[inline]
    pub fn peeled(&self) -> (&Value, Labels) {
        match self {
            Value::Labeled { labels, value } => (value, labels.clone()),
            plain => (plain, Labels::default()),
        }
    }

    /// The value beneath its labels, if it has any: itself otherwise.
    #[must_use]
    #[inline]
    pub fn beneath(&self) -> &Value {
        match self {
            Value::Labeled { value, .. } => value,
            plain => plain,
        }
    }

    /// The value beneath its labels, taken out, and its own labels.
    #[must_use]
    #[inline]
    pub fn into_peeled(self) -> (Value, Labels) {
        match self {
            Value::Labeled { labels, value } => (
                Arc::try_unwrap(value).unwrap_or_else(|v| (*v).clone()),
                labels,
            ),
            plain => (plain, Labels::default()),
        }
    }
}

/// Every label on `value` or anywhere inside it.
#[must_use]
pub fn within(value: &Value) -> Labels {
    let mut found = BTreeSet::new();
    stripped(value, &mut found);
    Labels::from_set(found)
}

/// What an operation that reads `values` computes from: each value with every label in
/// it taken off, and all of those labels together.
#[must_use]
pub fn read(values: &[Value]) -> (Vec<Value>, Labels) {
    let mut found = BTreeSet::new();
    let plain = values
        .iter()
        .map(|value| stripped(value, &mut found).unwrap_or_else(|| value.clone()))
        .collect();
    (plain, Labels::from_set(found))
}

/// `value` with every label in it taken off, gathering them into `found`: `None` when it
/// had none, so a value without labels is never copied.
fn stripped(value: &Value, found: &mut BTreeSet<Arc<str>>) -> Option<Value> {
    fn each<'v>(
        values: impl Iterator<Item = &'v Value>,
        found: &mut BTreeSet<Arc<str>>,
    ) -> Option<Vec<Value>> {
        let mut changed: Option<Vec<Value>> = None;
        let mut seen: Vec<&Value> = Vec::new();
        for value in values {
            match (stripped(value, found), &mut changed) {
                (Some(plain), Some(out)) => out.push(plain),
                (Some(plain), None) => {
                    let mut out: Vec<Value> = seen.iter().map(|&v| v.clone()).collect();
                    out.push(plain);
                    changed = Some(out);
                }
                (None, Some(out)) => out.push(value.clone()),
                (None, None) => seen.push(value),
            }
        }
        changed
    }
    match value {
        Value::Labeled { labels, value } => {
            found.extend(labels.0.iter().flat_map(|set| set.iter().cloned()));
            Some(stripped(value, found).unwrap_or_else(|| (**value).clone()))
        }
        Value::List { items } => each(items.iter(), found).map(Value::list),
        Value::Map { entries } => each(entries.values(), found)
            .map(|values| Value::map(entries.keys().cloned().zip(values).collect())),
        Value::Record { name, fields } => {
            each(fields.iter().map(|(_, v)| v), found).map(|values| Value::Record {
                name: Arc::clone(name),
                fields: Arc::new(
                    fields
                        .iter()
                        .map(|(field, _)| Arc::clone(field))
                        .zip(values)
                        .collect(),
                ),
            })
        }
        Value::Variant {
            owner,
            name,
            payload,
        } => each(payload.iter(), found).map(|payload| Value::Variant {
            owner: Arc::clone(owner),
            name: Arc::clone(name),
            payload: Arc::new(payload),
        }),
        _ => None,
    }
}

/// The operands of a binary operator as it computes on them, and the labels its result
/// carries. Two lists that `++` joins keep each item's own labels, and the result carries
/// both lists' own; anything else is read whole.
#[must_use]
pub fn operands(concat: bool, l: Value, r: Value) -> (Value, Value, Labels) {
    let lists = |v: &Value| matches!(v.beneath(), Value::List { .. });
    if concat && lists(&l) && lists(&r) {
        let (l, a) = l.into_peeled();
        let (r, b) = r.into_peeled();
        return (l, r, a.join(&b));
    }
    let (mut plain, labels) = read(&[l, r]);
    let r = plain.pop().unwrap_or(Value::Unit);
    let l = plain.pop().unwrap_or(Value::Unit);
    (l, r, labels)
}

/// Run a mutating prelude method on `slot`, which may carry labels (M31). The method
/// works on the collection beneath them. What it stores keeps its own labels. A position
/// or a key it is given adds its labels to the collection, since where a value went says
/// something about it. What it takes out carries the collection's labels. `sort` reads
/// every item, so the collection carries all of their labels.
pub(crate) fn mutate(
    slot: &mut Value,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, crate::value::EvalError>> {
    let mut gained = Labels::default();
    let given: Vec<Value> = match (name, args) {
        ("insert" | "set", [at, x]) => {
            let (at, by) = at.clone().into_peeled();
            gained.add(&by);
            vec![at, x.clone()]
        }
        ("remove", [at]) => {
            let (at, by) = at.clone().into_peeled();
            gained.add(&by);
            vec![at]
        }
        // Each item moved from a labeled list carries that list's labels.
        ("extend", [more]) => match more.clone().into_peeled() {
            (Value::List { items }, by) if !by.is_empty() => vec![Value::list(
                items.iter().map(|item| item.clone().labeled(&by)).collect(),
            )],
            (more, _) => vec![more],
        },
        _ => args.to_vec(),
    };
    let inner: &mut Value = match &mut *slot {
        Value::Labeled { value, .. } => Arc::make_mut(value),
        plain => plain,
    };
    if name == "sort" {
        let (mut plain, by) = read(std::slice::from_ref(inner));
        gained.add(&by);
        if let Some(plain) = plain.pop() {
            *inner = plain;
        }
    }
    let result = crate::stdlib::call_mutating(inner, name, &given)?;
    if !gained.is_empty() {
        let taken = std::mem::replace(slot, Value::Unit);
        *slot = taken.labeled(&gained);
    }
    let own = slot.peeled().1;
    Some(result.map(|value| match value {
        Value::Unit => value,
        value => value.labeled(&own),
    }))
}

// --- What the prelude does with what it is given ------------------------------------

/// How a prelude method treats what it is given, for its labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Treats {
    /// It computes from its receiver and arguments, so its result carries every label
    /// in them.
    Reads,
    /// It moves values, or reads only a container's shape. Its result keeps the labels
    /// of what it moved and adds the receiver's own labels and its arguments'. The
    /// argument at `kept`, if there is one, is moved as it is and adds nothing.
    Moves {
        /// The argument moved as it is, if there is one.
        kept: Option<usize>,
    },
}

/// The prelude methods that move values or read only a shape, by the kind of value they
/// are called on: data, beside the prelude's own table. A method not here reads what it
/// is given, which is the safe way to be wrong.
const MOVES: &[(Receiver, &str, Option<usize>)] = &[
    (Receiver::List, "get", None),
    (Receiver::List, "first", None),
    (Receiver::List, "last", None),
    (Receiver::List, "slice", None),
    (Receiver::List, "take", None),
    (Receiver::List, "skip", None),
    (Receiver::List, "reversed", None),
    (Receiver::List, "len", None),
    (Receiver::List, "is_empty", None),
    (Receiver::Map, "get", None),
    (Receiver::Map, "get_or", Some(1)),
    (Receiver::Map, "contains", None),
    (Receiver::Map, "keys", None),
    (Receiver::Map, "values", None),
    (Receiver::Map, "entries", None),
    (Receiver::Map, "len", None),
    (Receiver::Map, "is_empty", None),
    (Receiver::Option, "unwrap", None),
    (Receiver::Option, "unwrap_or", Some(0)),
    (Receiver::Option, "is_some", None),
    (Receiver::Option, "is_none", None),
    (Receiver::Result, "unwrap", None),
    (Receiver::Result, "unwrap_or", Some(0)),
    (Receiver::Result, "ok", None),
    (Receiver::Result, "err", None),
    (Receiver::Result, "is_ok", None),
    (Receiver::Result, "is_err", None),
];

/// How the prelude method `name` on `receiver` (a value beneath its labels) treats what
/// it is given.
#[must_use]
pub fn treats(receiver: &Value, name: &str) -> Treats {
    let kind = crate::stdlib::receiver_of(receiver);
    MOVES
        .iter()
        .find(|(on, method, _)| Some(*on) == kind && *method == name)
        .map_or(Treats::Reads, |&(_, _, kept)| Treats::Moves { kept })
}

// --- Where data comes from and goes ------------------------------------------------

/// A place a `--label` names as a source or a `--clear` as where data may go: `fs:out`,
/// `net:api.github.com`, `model:anthropic/claude-opus-5-5`, `env:TOKEN`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// A file, or a directory and what is beneath it, by its real path.
    Fs(String),
    /// A host, exactly.
    Net(String),
    /// A model, `provider/id`.
    Model(String),
    /// An environment variable, by name: a source only.
    Env(String),
}

impl Place {
    /// Read a place as a flag writes it.
    ///
    /// # Errors
    ///
    /// When it names no kind of place, or an empty one.
    pub fn parse(text: &str) -> Result<Place, String> {
        let Some((kind, rest)) = text.split_once(':') else {
            return Err(format!(
                "`{text}` is not a place: write `fs:<path>`, `net:<host>`, \
                 `model:<provider>/<id>`, or `env:<NAME>`"
            ));
        };
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(format!("`{text}` names no {kind}"));
        }
        match kind.trim() {
            "fs" => Ok(Place::Fs(rest.to_string())),
            "net" => {
                if rest.contains(['/', ':', '@', ' ']) {
                    return Err(format!(
                        "`{rest}` is not a host: `net:` takes a host alone, like \
                         `net:api.github.com`"
                    ));
                }
                Ok(Place::Net(rest.to_ascii_lowercase()))
            }
            "model" if rest.contains('/') => Ok(Place::Model(rest.to_string())),
            "model" => Err(format!(
                "`{rest}` is not a model: one is written provider/id, like \
                 `model:anthropic/claude-opus-5-5`"
            )),
            "env" => Ok(Place::Env(rest.to_string())),
            other => Err(format!(
                "`{other}` is not a kind of place: it is `fs`, `net`, `model`, or `env`"
            )),
        }
    }

    /// The place as a flag writes it.
    #[must_use]
    pub fn written(&self) -> String {
        match self {
            Place::Fs(path) => format!("fs:{path}"),
            Place::Net(host) => format!("net:{host}"),
            Place::Model(id) => format!("model:{id}"),
            Place::Env(name) => format!("env:{name}"),
        }
    }
}

/// Whether `text` can be a label: a name, as a program writes one.
#[must_use]
pub fn is_label(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// One `--label` or `--clear` flag: a label, and a place.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    /// The label.
    pub label: Arc<str>,
    /// The place it labels, or is cleared for.
    pub place: Place,
}

impl Rule {
    /// Read `<label>=<place>`.
    ///
    /// # Errors
    ///
    /// When the label is not a name, there is more than one, or the place does not read.
    pub fn parse(text: &str) -> Result<Rule, String> {
        let Some((label, place)) = text.split_once('=') else {
            return Err(format!(
                "`{text}` is not `<label>=<place>`, like `internal=fs:data`"
            ));
        };
        let label = label.trim();
        if label.contains(',') {
            return Err(format!(
                "`{label}`: one label to a flag; repeat the flag for another"
            ));
        }
        if !is_label(label) {
            return Err(format!(
                "`{label}` is not a label: a label is a name, like `internal`"
            ));
        }
        Ok(Rule {
            label: label.into(),
            place: Place::parse(place.trim())?,
        })
    }

    /// The rule as its flag writes it, without the flag: `internal=fs:data`.
    #[must_use]
    pub fn written(&self) -> String {
        format!("{}={}", self.label, self.place.written())
    }
}

/// The operator's labels and clearances for a run: what each source's answers are
/// labeled, and where data carrying each label may go. Nothing is cleared by default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// `--label`: what a place answers carries the label.
    pub sources: Vec<Rule>,
    /// `--clear`: data carrying the label may go to the place.
    pub clearances: Vec<Rule>,
}

impl Rules {
    /// Read the `--label` and `--clear` flags, as the operator wrote them.
    ///
    /// # Errors
    ///
    /// When one does not read, or a `--clear` names an environment variable, which is
    /// never sent anything.
    pub fn parse(labels: &[String], clears: &[String]) -> Result<Rules, String> {
        let mut rules = Rules::default();
        for text in labels {
            rules
                .sources
                .push(Rule::parse(text).map_err(|why| format!("--label {text}: {why}"))?);
        }
        for text in clears {
            let rule = Rule::parse(text).map_err(|why| format!("--clear {text}: {why}"))?;
            if matches!(rule.place, Place::Env(_)) {
                return Err(format!(
                    "--clear {text}: the environment is a source, and nothing is sent to it"
                ));
            }
            rules.clearances.push(rule);
        }
        rules.sources.sort();
        rules.sources.dedup();
        rules.clearances.sort();
        rules.clearances.dedup();
        Ok(rules)
    }

    /// Whether there are no rules: no `--label` and no `--clear`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.clearances.is_empty()
    }

    /// The `--label` flags' rules as written, for a journal's header.
    #[must_use]
    pub fn sources_written(&self) -> Vec<String> {
        self.sources.iter().map(Rule::written).collect()
    }

    /// The `--clear` flags' rules as written, for a journal's header.
    #[must_use]
    pub fn clearances_written(&self) -> Vec<String> {
        self.clearances.iter().map(Rule::written).collect()
    }

    /// Every `fs:` path the rules name, once each: what a run resolves before it starts.
    #[must_use]
    pub fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self
            .sources
            .iter()
            .chain(&self.clearances)
            .filter_map(|rule| match &rule.place {
                Place::Fs(path) => Some(path.as_str()),
                _ => None,
            })
            .collect();
        paths.sort_unstable();
        paths.dedup();
        paths
    }
}

/// Where an operation reads or sends: a real path, a host, a model, or a variable.
#[derive(Clone, Copy, Debug)]
pub enum Here<'p> {
    /// A real path.
    Fs(&'p Path),
    /// A host.
    Net(&'p str),
    /// A model, as `provider/id`.
    Model(&'p str),
    /// An environment variable.
    Env(&'p str),
}

/// The operator's rules as a run holds them, each `fs:` place resolved to where it
/// really is, so a link cannot lead a write out of a cleared directory.
#[derive(Clone, Debug, Default)]
pub struct Held {
    rules: Arc<Rules>,
    roots: Vec<(String, PathBuf)>,
}

impl Held {
    /// The rules, with each path they name resolved (see [`Rules::paths`]).
    #[must_use]
    pub fn new(rules: Arc<Rules>, roots: Vec<(String, PathBuf)>) -> Held {
        Held { rules, roots }
    }

    fn at(&self, place: &Place, here: Here<'_>) -> bool {
        match (place, here) {
            (Place::Fs(path), Here::Fs(real)) => self
                .roots
                .iter()
                .find(|(written, _)| written == path)
                .is_some_and(|(_, root)| crate::broker::beneath(real, root)),
            (Place::Net(host), Here::Net(asked)) => host.eq_ignore_ascii_case(asked),
            (Place::Model(id), Here::Model(asked)) | (Place::Env(id), Here::Env(asked)) => {
                id == asked
            }
            _ => false,
        }
    }

    /// The labels the operator put on what `here` answers.
    #[must_use]
    pub fn of_source(&self, here: Here<'_>) -> Labels {
        Labels::of(
            self.rules
                .sources
                .iter()
                .filter(|rule| self.at(&rule.place, here))
                .map(|rule| Arc::clone(&rule.label)),
        )
    }

    /// The labels in `sent` that nothing clears for `here`, in order.
    #[must_use]
    pub fn uncleared(&self, sent: &Labels, here: Here<'_>) -> Vec<String> {
        sent.iter()
            .filter(|label| {
                !self
                    .rules
                    .clearances
                    .iter()
                    .any(|rule| &*rule.label == *label && self.at(&rule.place, here))
            })
            .map(str::to_string)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_join_as_sets_and_print_as_a_program_declares_them() {
        let a = Labels::of(["pii", "internal"]);
        let b = Labels::of(["internal"]);
        assert_eq!(a.join(&b), a);
        assert_eq!(b.join(&a), a);
        assert_eq!(a.to_string(), "{internal, pii}");
        assert!(Labels::default().is_empty());
        assert_eq!(Labels::default().join(&b), b);
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"["internal","pii"]"#);
    }

    #[test]
    fn a_value_is_wrapped_once_and_peeled_whole() {
        let one = Value::str("x").labeled(&Labels::of(["a"]));
        let two = one.clone().labeled(&Labels::of(["b"]));
        let (inner, labels) = two.peeled();
        assert_eq!(inner, &Value::str("x"));
        assert_eq!(labels, Labels::of(["a", "b"]));
        assert_eq!(Value::int(3).labeled(&Labels::default()), Value::int(3));
    }

    #[test]
    fn reading_takes_off_every_label_inside_and_copies_only_what_had_one() {
        let name = Value::str("Portland").labeled(&Labels::of(["internal"]));
        let site = Value::Record {
            name: "Site".into(),
            fields: Arc::new(vec![
                ("id".into(), Value::str("PDX")),
                ("name".into(), name),
            ]),
        };
        let list = Value::list(vec![Value::int(1), Value::some(site)]);
        let (plain, labels) = read(std::slice::from_ref(&list));
        assert_eq!(labels, Labels::of(["internal"]));
        assert_eq!(within(&list), labels);
        assert_eq!(within(&plain[0]), Labels::default());
        assert_eq!(
            plain[0].to_string(),
            r#"[1, Some(Site { id: "PDX", name: "Portland" })]"#
        );
        let untouched = Value::list(vec![Value::int(1)]);
        let (same, none) = read(std::slice::from_ref(&untouched));
        assert!(none.is_empty());
        assert_eq!(same[0], untouched);
    }

    #[test]
    fn a_rule_reads_one_label_and_one_place() {
        let rule = Rule::parse("private=net:API.GitHub.com").unwrap();
        assert_eq!(rule.place, Place::Net("api.github.com".into()));
        assert_eq!(rule.written(), "private=net:api.github.com");
        assert_eq!(
            Rule::parse("internal=model:anthropic/claude-opus-5-5")
                .unwrap()
                .place,
            Place::Model("anthropic/claude-opus-5-5".into())
        );
        for (bad, says) in [
            ("internal", "is not `<label>=<place>`"),
            ("a,b=fs:out", "one label to a flag"),
            ("my label=fs:out", "is not a label"),
            ("internal=out", "is not a place"),
            ("internal=net:https://x.com/y", "is not a host"),
            ("internal=model:claude", "is not a model"),
            ("internal=disk:out", "is not a kind of place"),
            ("internal=fs:", "names no fs"),
        ] {
            let why = Rule::parse(bad).unwrap_err();
            assert!(why.contains(says), "{bad}: {why}");
        }
        let why = Rules::parse(&[], &["secret=env:TOKEN".to_string()]).unwrap_err();
        assert!(why.contains("nothing is sent to it"), "{why}");
    }

    #[test]
    fn held_rules_match_by_host_model_variable_and_real_path_beneath() {
        let rules = Rules::parse(
            &[
                "private=net:api.github.com".into(),
                "secret=env:TOKEN".into(),
            ],
            &["private=fs:out".into(), "private=model:a/b".into()],
        )
        .unwrap();
        assert_eq!(rules.paths(), vec!["out"]);
        let root = PathBuf::from("labels-root");
        let held = Held::new(Arc::new(rules), vec![("out".into(), root.clone())]);
        let private = Labels::of(["private"]);
        assert_eq!(held.of_source(Here::Net("API.github.com")), private);
        assert!(held.of_source(Here::Net("github.com")).is_empty());
        assert_eq!(held.of_source(Here::Env("TOKEN")), Labels::of(["secret"]));
        assert!(held
            .uncleared(&private, Here::Fs(&root.join("a.txt")))
            .is_empty());
        assert!(held.uncleared(&private, Here::Model("a/b")).is_empty());
        assert_eq!(
            held.uncleared(&Labels::of(["private", "secret"]), Here::Model("a/b")),
            vec!["secret"]
        );
        assert_eq!(
            held.uncleared(&private, Here::Fs(Path::new("elsewhere"))),
            vec!["private"]
        );
        assert_eq!(
            held.uncleared(&private, Here::Net("api.github.com")),
            vec!["private"]
        );
    }

    #[test]
    fn every_method_the_table_says_moves_is_a_prelude_method() {
        for (receiver, name, kept) in MOVES {
            let method = wyrd_check::prelude::METHODS
                .iter()
                .find(|m| m.receiver == *receiver && m.name == *name)
                .unwrap_or_else(|| panic!("{receiver:?}.{name} is not in the prelude"));
            assert!(!method.mutating, "{name} changes what it is called on");
            if let Some(kept) = kept {
                assert!(
                    method.arity.iter().any(|n| n > kept),
                    "{name}: no argument {kept}"
                );
            }
        }
    }

    #[test]
    fn methods_that_move_are_told_from_methods_that_read() {
        let list = Value::list(vec![]);
        assert_eq!(treats(&list, "get"), Treats::Moves { kept: None });
        assert_eq!(treats(&list, "join"), Treats::Reads);
        assert_eq!(treats(&list, "contains"), Treats::Reads);
        let map = Value::map(std::collections::BTreeMap::new());
        assert_eq!(treats(&map, "get_or"), Treats::Moves { kept: Some(1) });
        assert_eq!(treats(&map, "contains"), Treats::Moves { kept: None });
        assert_eq!(
            treats(&Value::none(), "unwrap_or"),
            Treats::Moves { kept: Some(0) }
        );
        assert_eq!(treats(&Value::str("s"), "len"), Treats::Reads);
    }
}

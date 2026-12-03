//! Runtime values and errors.
//!
//! Values have **value semantics** (§9.2): assigning or passing one never lets two
//! names observe each other's writes. Strings and collections live behind an [`Arc`]
//! and are copied only when written through a shared handle (copy-on-write), so
//! passing a large list is O(1) and only the first write after sharing pays for a
//! copy. `Arc` rather than `Rc` because a run executes on its own thread and hands its
//! result back.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use thiserror::Error;
use wyrd_syntax::diagnostic::{Diagnostic, Repair, Severity};
use wyrd_syntax::Span;

/// The enum name carried by the built-in `Ok` / `Err` variants.
pub const RESULT: &str = "Result";
/// The enum name carried by the built-in `Some` / `None` variants.
pub const OPTION: &str = "Option";

/// A runtime value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `()`: what a call made for what it does gives back.
    Unit,
    /// `true` or `false`.
    Bool {
        /// The value.
        value: bool,
    },
    /// A 64-bit whole number. Arithmetic that leaves its range stops the run.
    Int {
        /// The value.
        value: i64,
    },
    /// A 64-bit floating-point number.
    Float {
        /// The value.
        value: f64,
    },
    /// Text.
    Str {
        /// The text.
        value: Arc<str>,
    },
    /// A list.
    List {
        /// Its items, in order.
        items: Arc<Vec<Value>>,
    },
    /// An ordered map. Iteration follows key order, never insertion or hash order, so a
    /// program that walks a map behaves the same on every run and machine (§16.1).
    Map {
        /// Its entries, in key order.
        entries: Arc<BTreeMap<Key, Value>>,
    },
    /// A record — an instance of a declared `struct`, fields in declaration order.
    Record {
        /// The struct's name.
        name: Arc<str>,
        /// Each field's name and value, in declaration order.
        fields: Arc<Vec<(Arc<str>, Value)>>,
    },
    /// A variant of an enum: a declared one (`Risk.Low`, `Shape.Circle(2.0)`) or the
    /// built-in `Result` / `Option`.
    Variant {
        /// The enum's name: `Risk`, or `Result` or `Option`.
        owner: Arc<str>,
        /// The case's name: `Low`, `Ok`.
        name: Arc<str>,
        /// Its values, in order; empty for a case that carries none.
        payload: Arc<Vec<Value>>,
    },
    /// A reference to a top-level function, so a function can be passed as an
    /// argument (`with_seed(roll)`) — the shape §9.3's `with_seed` example needs.
    Fn {
        /// The function's name.
        name: String,
    },
    /// A function literal, `fn(x) { x * 2 }`: which literal it is (`def`, an index the
    /// interpreter assigns per run) and the values of the locals it closed over, taken
    /// when it was made (§9.2) — later changes to those locals are not seen.
    Closure {
        /// Which literal it is.
        def: usize,
        /// Each local it closed over, with its value when the literal was made.
        captured: Arc<Vec<(String, Value)>>,
    },
    /// A **capability**: authority as a value (§9.4). The value is only a handle; the
    /// authority itself lives in the broker, which is what makes attenuation,
    /// metering, and revocation enforceable rather than advisory.
    Capability {
        /// The capability's type name.
        name: String,
        /// Its handle in the broker.
        id: usize,
    },
    /// A **principal**: who code runs as, with the lineage it was derived through
    /// (§9.5). A program cannot make one from text — only the runtime mints the one a
    /// run acts as, and a program derives others from it.
    Principal {
        /// The principal.
        principal: wyrd_store::Principal,
    },
    /// An **actor** (§13.6, M24): a handle on one of the run's actors, whose mailbox,
    /// state, behavior, and supervision policy live in the run's scheduler, as a
    /// capability's authority lives in the broker. Only `Actor.spawn` makes one, so code
    /// can message only the actors it made or was handed.
    Actor {
        /// Its handle in the run's scheduler.
        id: usize,
        /// Its name, unique in the run: `worker#2`.
        name: Arc<str>,
    },
    /// A value carrying **labels** (§11.3, M31, ADR-0036), names for what kind of data
    /// it is: `internal`, `pii`. Only a labeled value is wrapped, and never twice. An
    /// operation peels the wrapper, computes on the value beneath, and labels its
    /// result (see [`crate::labels`]).
    Labeled {
        /// The labels it carries.
        labels: crate::labels::Labels,
        /// The value beneath.
        value: Arc<Value>,
    },
}

/// A map key: the values with a total order that is stable across runs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// `true` or `false`.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// Text.
    Str(Arc<str>),
}

impl Key {
    /// The key for a value, if the value can be one.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Key> {
        match value {
            Value::Bool { value } => Some(Key::Bool(*value)),
            Value::Int { value } => Some(Key::Int(*value)),
            Value::Str { value } => Some(Key::Str(Arc::clone(value))),
            _ => None,
        }
    }

    /// The key as an ordinary value.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Key::Bool(value) => Value::Bool { value: *value },
            Key::Int(value) => Value::Int { value: *value },
            Key::Str(value) => Value::Str {
                value: Arc::clone(value),
            },
        }
    }
}

impl Value {
    /// A text value.
    #[must_use]
    pub fn str(value: impl Into<Arc<str>>) -> Value {
        Value::Str {
            value: value.into(),
        }
    }

    /// An `Int`.
    #[must_use]
    pub fn int(value: i64) -> Value {
        Value::Int { value }
    }

    /// A `Bool`.
    #[must_use]
    pub fn bool(value: bool) -> Value {
        Value::Bool { value }
    }

    /// A list of `items`.
    #[must_use]
    pub fn list(items: Vec<Value>) -> Value {
        Value::List {
            items: Arc::new(items),
        }
    }

    /// A map of `entries`.
    #[must_use]
    pub fn map(entries: BTreeMap<Key, Value>) -> Value {
        Value::Map {
            entries: Arc::new(entries),
        }
    }

    /// A variant of `owner` with the given payload.
    #[must_use]
    pub fn variant(owner: &str, name: &str, payload: Vec<Value>) -> Value {
        Value::Variant {
            owner: owner.into(),
            name: name.into(),
            payload: Arc::new(payload),
        }
    }

    /// `Ok(value)`.
    #[must_use]
    pub fn ok(value: Value) -> Value {
        Value::variant(RESULT, "Ok", vec![value])
    }

    /// `Err(value)`.
    #[must_use]
    pub fn err(value: Value) -> Value {
        Value::variant(RESULT, "Err", vec![value])
    }

    /// `Some(value)`.
    #[must_use]
    pub fn some(value: Value) -> Value {
        Value::variant(OPTION, "Some", vec![value])
    }

    /// `None`.
    #[must_use]
    pub fn none() -> Value {
        Value::variant(OPTION, "None", Vec::new())
    }

    /// `Some(value)` when present, `None` otherwise.
    #[must_use]
    pub fn option(value: Option<Value>) -> Value {
        value.map_or_else(Value::none, Value::some)
    }

    /// The text, if this is a text value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str { value } => Some(value),
            _ => None,
        }
    }

    /// The number, if this is an `Int`.
    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int { value } => Some(*value),
            _ => None,
        }
    }

    /// The type a diagnostic should name: the record or enum name for those, the
    /// built-in kind otherwise.
    #[must_use]
    pub fn type_name(&self) -> &str {
        match self {
            Value::Unit => "Unit",
            Value::Bool { .. } => "Bool",
            Value::Int { .. } => "Int",
            Value::Float { .. } => "Float",
            Value::Str { .. } => "Str",
            Value::List { .. } => "List",
            Value::Map { .. } => "Map",
            Value::Record { name, .. } => name,
            Value::Variant { owner, .. } => owner,
            Value::Fn { .. } | Value::Closure { .. } => "Fn",
            Value::Capability { .. } => "Capability",
            Value::Principal { .. } => "Principal",
            Value::Actor { .. } => "Actor",
            Value::Labeled { value, .. } => value.type_name(),
        }
    }

    /// The value as a program writes it, text in quotes wherever it is: how a
    /// counterexample is shown (M27), so it can be pasted back into a call.
    #[must_use]
    pub fn written(&self) -> String {
        struct Written<'v>(&'v Value);
        impl fmt::Display for Written<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.render(f, true, false)
            }
        }
        Written(self).to_string()
    }

    /// The value as a run's report shows it: as it prints, with the labels on each part
    /// written after it (`"Portland" @ {internal}`, M31). A value without labels shows
    /// exactly as it prints.
    #[must_use]
    pub fn shown(&self) -> String {
        struct Shown<'v>(&'v Value);
        impl fmt::Display for Shown<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.render(f, false, true)
            }
        }
        Shown(self).to_string()
    }

    /// Render for display. A string is shown raw at the top level and quoted inside a
    /// collection, so `[1, "1"]` stays unambiguous. Labels are shown only when `labels`
    /// asks for them: printing a value is not where its labels go.
    fn render(&self, f: &mut fmt::Formatter<'_>, nested: bool, labels: bool) -> fmt::Result {
        match self {
            Value::Unit => f.write_str("()"),
            Value::Bool { value } => write!(f, "{value}"),
            Value::Int { value } => write!(f, "{value}"),
            Value::Float { value } => write_float(f, *value),
            Value::Str { value } if nested => write_quoted(f, value),
            Value::Str { value } => f.write_str(value),
            Value::List { items } => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    item.render(f, true, labels)?;
                }
                f.write_str("]")
            }
            Value::Map { entries } => {
                f.write_str("{")?;
                for (i, (key, value)) in entries.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    key.to_value().render(f, true, labels)?;
                    f.write_str(": ")?;
                    value.render(f, true, labels)?;
                }
                f.write_str("}")
            }
            Value::Record { name, fields } => {
                write!(f, "{name} {{")?;
                for (i, (field, value)) in fields.iter().enumerate() {
                    f.write_str(if i == 0 { " " } else { ", " })?;
                    write!(f, "{field}: ")?;
                    value.render(f, true, labels)?;
                }
                f.write_str(if fields.is_empty() { "}" } else { " }" })
            }
            Value::Variant {
                owner,
                name,
                payload,
            } => {
                // The built-in variants are written bare in source; declared ones are
                // qualified (`Risk.Low`), and display mirrors how each is written.
                if &**owner != RESULT && &**owner != OPTION {
                    write!(f, "{owner}.")?;
                }
                f.write_str(name)?;
                if !payload.is_empty() {
                    f.write_str("(")?;
                    for (i, item) in payload.iter().enumerate() {
                        if i > 0 {
                            f.write_str(", ")?;
                        }
                        item.render(f, true, labels)?;
                    }
                    f.write_str(")")?;
                }
                Ok(())
            }
            Value::Fn { name } => write!(f, "<fn {name}>"),
            Value::Closure { .. } => f.write_str("<fn>"),
            Value::Capability { name, id } => write!(f, "<cap {name}#{id}>"),
            // The chain is how a person reads a principal: `human:satchel/agent:bot`.
            Value::Principal { principal } => write!(f, "{principal}"),
            Value::Actor { name, .. } => write!(f, "<actor {name}>"),
            Value::Labeled { labels: on, value } if labels => {
                value.render(f, true, true)?;
                write!(f, " @ {on}")
            }
            Value::Labeled { value, .. } => value.render(f, nested, false),
        }
    }
}

/// A float always shows that it is one: `2.0`, not `2`.
fn write_float(f: &mut fmt::Formatter<'_>, value: f64) -> fmt::Result {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e16 {
        write!(f, "{value:.1}")
    } else {
        write!(f, "{value}")
    }
}

fn write_quoted(f: &mut fmt::Formatter<'_>, value: &str) -> fmt::Result {
    f.write_str("\"")?;
    for c in value.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\t' => f.write_str("\\t")?,
            '\r' => f.write_str("\\r")?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.render(f, false, false)
    }
}

/// The `--json` shape of a value: every value is an object tagged with its `kind`,
/// so a consumer never has to guess (`wyrd.run.v0`, §16.5). Written by hand rather
/// than derived so the schema is explicit and survives refactors of this enum.
impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        self.entries(&mut map)?;
        map.end()
    }
}

impl Value {
    /// The entries of the value's `--json` shape.
    fn entries<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        match self {
            Value::Unit => map.serialize_entry("kind", "unit")?,
            Value::Bool { value } => {
                map.serialize_entry("kind", "bool")?;
                map.serialize_entry("value", value)?;
            }
            Value::Int { value } => {
                map.serialize_entry("kind", "int")?;
                map.serialize_entry("value", value)?;
            }
            Value::Float { value } => {
                map.serialize_entry("kind", "float")?;
                map.serialize_entry("value", value)?;
            }
            Value::Str { value } => {
                map.serialize_entry("kind", "str")?;
                map.serialize_entry("value", &**value)?;
            }
            Value::List { items } => {
                map.serialize_entry("kind", "list")?;
                map.serialize_entry("items", &**items)?;
            }
            Value::Map { entries } => {
                map.serialize_entry("kind", "map")?;
                map.serialize_entry("entries", &Entries(entries))?;
            }
            Value::Record { name, fields } => {
                map.serialize_entry("kind", "record")?;
                map.serialize_entry("name", &**name)?;
                map.serialize_entry("fields", &Fields(fields))?;
            }
            Value::Variant {
                owner,
                name,
                payload,
            } => {
                map.serialize_entry("kind", "variant")?;
                map.serialize_entry("enum", &**owner)?;
                map.serialize_entry("name", &**name)?;
                map.serialize_entry("payload", &**payload)?;
            }
            Value::Fn { name } => {
                map.serialize_entry("kind", "fn")?;
                map.serialize_entry("name", name)?;
            }
            // A function literal has no name; `null` says so rather than inventing one.
            Value::Closure { .. } => {
                map.serialize_entry("kind", "fn")?;
                map.serialize_entry("name", &None::<&str>)?;
            }
            Value::Capability { name, id } => {
                map.serialize_entry("kind", "capability")?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("id", id)?;
            }
            Value::Principal { principal } => {
                map.serialize_entry("kind", "principal")?;
                map.serialize_entry("chain", &principal.to_string())?;
                map.serialize_entry("id", &principal.id().to_hex())?;
            }
            Value::Actor { id, name } => {
                map.serialize_entry("kind", "actor")?;
                map.serialize_entry("name", &**name)?;
                map.serialize_entry("id", id)?;
            }
            // The shape of the value beneath, with its labels beside it (M31): a consumer
            // that reads only `kind` reads it as it would the value without them.
            Value::Labeled { labels, value } => {
                value.entries(map)?;
                map.serialize_entry("labels", labels)?;
            }
        }
        Ok(())
    }
}

/// Map entries as `[{"key": …, "value": …}, …]` — keys are values, not just strings.
struct Entries<'a>(&'a BTreeMap<Key, Value>);

impl Serialize for Entries<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (key, value) in self.0 {
            seq.serialize_element(&Entry {
                key: key.to_value(),
                value,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct Entry<'a> {
    key: Value,
    value: &'a Value,
}

/// Record fields as a JSON object, in declaration order.
struct Fields<'a>(&'a [(Arc<str>, Value)]);

impl Serialize for Fields<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (name, value) in self.0 {
            map.serialize_entry(&**name, value)?;
        }
        map.end()
    }
}

/// What a run was stopped from sending, and where (M31): boxed in [`EvalError`], which
/// every failure carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowRefusal {
    /// The operation: `Fs.write`, `Net.post`, `Model.complete`.
    pub operation: String,
    /// The labels that nothing clears for the place, in order.
    pub labels: Vec<String>,
    /// Where the data would have gone, as a `--clear` names it: `net:example.com`.
    pub place: String,
}

impl FlowRefusal {
    /// The flags that would let it go: a `--clear` for each label.
    #[must_use]
    pub fn clear_flags(&self) -> String {
        self.labels
            .iter()
            .map(|label| format!("--clear {label}={}", self.place))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn labels_written(&self) -> String {
        labels_written(&self.labels)
    }

    fn them(&self) -> &'static str {
        them(&self.labels)
    }
}

/// Labels as a failure names them: `` `internal`, `pii` ``.
fn labels_written(labels: &[String]) -> String {
    let names: Vec<String> = labels.iter().map(|l| format!("`{l}`")).collect();
    names.join(", ")
}

/// The word for data carrying `labels`, by how many there are.
fn them(labels: &[String]) -> &'static str {
    if labels.len() == 1 {
        "it"
    } else {
        "them"
    }
}

/// What a policy's flow rule stopped a run from sending, where, and to whom (M34):
/// boxed in [`EvalError`], which every failure carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowDenial {
    /// The operation: `Fs.write`, `Net.post`, `Model.complete`.
    pub operation: String,
    /// The labels the rule denies, of those the data carried, in order.
    pub labels: Vec<String>,
    /// Where the data would have gone, as a clearance names it: `net:example.com`.
    pub place: String,
    /// The policy's name.
    pub policy: String,
    /// The policy's hash, whole, as the run's list of policies gives it: a report's
    /// reader finds the policy by it. The message shows its first twelve characters.
    pub hash: String,
    /// The rule, in canonical form.
    pub rule: String,
    /// The principal acting.
    pub principal: String,
}

impl FlowDenial {
    fn labels_written(&self) -> String {
        labels_written(&self.labels)
    }

    /// The policy's hash as a message shows it: its first twelve characters.
    fn short(&self) -> &str {
        self.hash.get(..12).unwrap_or(&self.hash)
    }

    fn them(&self) -> &'static str {
        them(&self.labels)
    }
}

/// What a policy refused a run, and to whom (M29): boxed in [`EvalError`], which every
/// failure carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRefusal {
    /// The policy's name.
    pub policy: String,
    /// The policy's hash, shortened as reports show it.
    pub hash: String,
    /// The rule, in canonical form.
    pub rule: String,
    /// The effect it denies.
    pub effect: String,
    /// The principal acting.
    pub principal: String,
}

/// A runtime failure.
///
/// Recoverable failure in Wyrd is a `Result` value (§9.7); these are the conditions
/// under which the *interpreter* cannot proceed — the stand-in for the `abort` effect,
/// which terminates the task and surfaces to supervision (§13.6).
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum EvalError {
    /// A name with nothing bound to it.
    #[error("`{0}` is not defined")]
    Unbound(String),
    /// An effect operation performed where no handler answers it.
    #[error("no handler is installed for effect operation `{0}`")]
    UnhandledEffect(String),
    /// An ambient effect reached the runtime outside the entry point's row. The checker
    /// should have rejected the program; the run stops rather than let the row lie.
    #[error(
        "`{effect}` was performed, but the entry point's row is `uses {{ {row} }}`; the \
         run was stopped so that its row stays an upper bound on what it does"
    )]
    EffectOutsideRow {
        /// The effect performed.
        effect: String,
        /// The entry point's row.
        row: String,
    },
    /// An effect a policy denies the principal acting when it was performed (M29,
    /// ADR-0034). The remedy is a change to the code or to the policy, which is a
    /// person's call, so there is no machine-applicable repair.
    #[error(
        "policy `{}` ({}) denies `{}` to `{}`: `{}`; the remedy is a change to the code or \
         to the policy",
        .0.policy, .0.hash, .0.effect, .0.principal, .0.rule
    )]
    PolicyRefused(Box<PolicyRefusal>),
    /// Data a run was about to send out of it carries a label nothing clears for where
    /// it would go (M31, ADR-0036). Nothing was sent. The repair is the operator's
    /// `--clear`, which only they can decide to give.
    #[error(
        "`{}` would send data labeled {} to `{}`, and no clearance lets {} go there",
        .0.operation, .0.labels_written(), .0.place, .0.them()
    )]
    FlowRefused(Box<FlowRefusal>),
    /// Data a run was about to send out of it carries a label a policy's flow rule
    /// denies to where it would go, for the principal acting (M34, ADR-0043). It is held
    /// before the clearances, so no `--clear` lets it go. The repair, where the code at
    /// the sink holds a `Declassify` that covers the labels, is the edit that takes them
    /// off there; otherwise the remedy is a person's call, and there is none.
    #[error(
        "`{}` would send data labeled {} to `{}`, and policy `{}` ({}) denies that to `{}`: \
         `{}`; no clearance lets {} go there, and the remedy is a declassification, or a \
         change to the code or to the policy",
        .0.operation, .0.labels_written(), .0.place, .0.policy, .0.short(), .0.principal,
        .0.rule, .0.them()
    )]
    FlowDenied(Box<FlowDenial>),
    /// A declassification the run would not make, whatever the capability covers (M32,
    /// ADR-0041): its reason is not text, is empty, or carries a label, or the labels it
    /// keeps are not a list of names. Nothing was declassified.
    #[error("not declassified: {0}")]
    DeclassifyRefused(String),
    /// A call with the wrong number of arguments.
    #[error("`{name}` expects {expected} argument(s), got {got}")]
    Arity {
        /// What was called.
        name: String,
        /// How many arguments it takes.
        expected: usize,
        /// How many it was given.
        got: usize,
    },
    /// An operator applied to values it does not take.
    #[error("cannot apply `{op}` to {lhs} and {rhs}")]
    BadOperands {
        /// The operator.
        op: String,
        /// What it was given on the left, by kind.
        lhs: String,
        /// What it was given on the right, by kind.
        rhs: String,
    },
    /// A method the value it was called on does not have.
    #[error("`.{method}` is not a method of {kind}")]
    NoSuchMethod {
        /// What it was called on, by kind.
        kind: String,
        /// The method.
        method: String,
    },
    /// A method that changes its receiver in place, called on a value that is not a
    /// variable or a field of one, so the change would be lost.
    #[error(
        "`{method}` modifies its receiver, so it must be called on a variable or a field of one"
    )]
    InPlaceOnValue {
        /// The method.
        method: String,
    },
    /// A field the value does not have.
    #[error("{owner} has no field `{field}`")]
    NoSuchField {
        /// What the value is.
        owner: String,
        /// The field.
        field: String,
    },
    /// An `Option` or a `Result` where the value inside it was meant (§9.7).
    #[error(
        "`{value}` is {}, and {needs} needs the value inside it{}",
        .wrapper.named(),
        if *.present { "" } else { ", and there is none" }
    )]
    WrappedValue {
        /// The value as written, shortened if long.
        value: String,
        /// Which it is.
        wrapper: Wrapper,
        /// What needed the contents: "`+`", "`.lower()`", "`.body`".
        needs: String,
        /// Whether there is a value inside (`Some`, `Ok`) or none (`None`, `Err`).
        present: bool,
    },
    /// Integer arithmetic that left the range of an `Int`, in the operation named.
    #[error("integer overflow in `{0}`")]
    Overflow(&'static str),
    /// A division or remainder by zero.
    #[error("division by zero")]
    DivisionByZero,
    /// A `match` where no arm's pattern fit the value.
    #[error("no match arm applied")]
    NoMatchingArm,
    /// A handler arm that resumed more than once.
    #[error("a continuation was resumed more than once (continuations are one-shot)")]
    ContinuationReused,
    /// The run used its whole budget of evaluation steps. That is a long run or a loop
    /// that never ends, and the budget alone cannot tell which.
    #[error("the run used its whole budget of {0} evaluation steps")]
    StepLimit(u64),
    /// A run's budget of steps was used up in compiled code, which counts a step at
    /// each call and each turn of a loop: coarser than the interpreter's count, so the
    /// same budget allows more work.
    #[error(
        "the run used its whole budget of {0} steps in compiled code, which counts a step \
         at each call and each turn of a loop"
    )]
    NativeStepLimit(u64),
    /// Calls nested deeper than the run's depth limit.
    #[error("call stack deeper than {0} frames")]
    StackOverflow(usize),
    /// Evaluation that would overflow the interpreter's own stack, at this call depth.
    #[error("evaluation nested too deeply for the interpreter's stack (at call depth {0})")]
    StackExhausted(usize),
    /// The broker refused an operation. `grant` names the flag that would permit it,
    /// when it was the operator's grant that refused: permitting it is their decision.
    #[error("capability denied: {message}")]
    Denied {
        /// What was refused, in words.
        message: String,
        /// The flag that would permit it, where the operator's grant refused it.
        grant: Option<String>,
        /// The limit that refused, as data, where it was a limit that did.
        limit: Option<Box<crate::broker::Refused>>,
    },
    /// The entry point asks for a capability this run was not granted. Nothing is
    /// granted by default (§9.4).
    #[error(
        "the entry point's `{parameter}: {capability}` asks for authority this run was \
         not granted (`--grant {grant}=…`)"
    )]
    Ungranted {
        /// The capability's type name.
        capability: String,
        /// The parameter that asks for it.
        parameter: String,
        /// The kind of grant that supplies it.
        grant: String,
    },
    /// A grant narrows a capability the entry point does not take, or by a parameter
    /// none of its operations has: a limit the operator asked for that nothing would
    /// be held to. The run does not start. `fix` is the flag that was probably meant.
    #[error("`--grant {grant}` narrows nothing: {why}")]
    NarrowsNothing {
        /// The grant, as the operator wrote it.
        grant: String,
        /// Why it narrows nothing.
        why: String,
        /// The flag that was probably meant.
        fix: Option<String>,
    },
    /// The run's host stopped it: a replay that diverged from its record, a journal
    /// that could no longer be written. The reason says which.
    #[error("the run was stopped: {0}")]
    Halted(String),
    /// Something a principal may not do (§9.5): act as a principal that is neither
    /// itself nor derived from it, revoke one it did not derive, or act at all once it
    /// or a principal it descends from has been revoked.
    #[error("principal refused: {0}")]
    PrincipalRefused(String),
    /// An operation of a capability the module declares, with no handler to answer
    /// it. Nothing outside the program implements such a capability.
    #[error(
        "nothing implements `{capability}.{operation}`: `{capability}` is declared in this \
         module, so a handler has to answer its operations"
    )]
    Unimplemented {
        /// The capability the module declares.
        capability: String,
        /// The operation performed.
        operation: String,
    },
    /// An actor's behavior failed, and its supervisor passed the failure up to the run
    /// (§13.6): the policy was to escalate, or to restart and the actor had been
    /// restarted as often as it allows. The span and repair are the failure's own, so
    /// the edit offered is the one that fixes what went wrong.
    #[error("actor `{actor}` failed {how}: {error}")]
    Escalated {
        /// The actor's name.
        actor: String,
        /// How the failure came to be passed up: "and its supervisor escalated",
        /// "again after 3 restarts".
        how: String,
        /// The failure.
        error: Box<EvalError>,
    },
    /// The run reached what is not written yet (§6.6): a function declared `= ???`, or
    /// `???` in a body, such as the arm a repair added for a case no arm covered.
    #[error("{}", hole(.function.as_deref()))]
    Hole {
        /// The function declared a hole, when it was one that was called.
        function: Option<String>,
    },
    /// Any other failure, in words.
    #[error("{0}")]
    Other(String),
}

/// What reaching a hole says.
fn hole(function: Option<&str>) -> String {
    match function {
        Some(name) => format!("`{name}` is a hole (`= ???`) with no body to run"),
        None => "the run reached a hole (`???`): what it stands for is not written yet".to_string(),
    }
}

/// An `Option` or a `Result`, as a runtime error names one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrapper {
    /// An `Option`.
    Option,
    /// A `Result`.
    Result,
}

impl Wrapper {
    /// "an `Option`" or "a `Result`".
    #[must_use]
    pub fn named(self) -> &'static str {
        match self {
            Wrapper::Option => "an `Option`",
            Wrapper::Result => "a `Result`",
        }
    }
}

/// An [`EvalError`] with the source span that raised it, plus whatever the program
/// managed to emit before failing.
///
/// Carrying the output is deliberate: a run that printed and *then* failed did both,
/// and a runtime whose whole premise is answerability should not discard half of what
/// happened just because the ending was a failure.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{error}")]
pub struct RuntimeError {
    /// The failure.
    pub error: EvalError,
    /// Where it was raised.
    pub span: Span,
    /// Lines written by `io.print` before the failure, in order.
    pub output: Vec<String>,
    /// The edit that would fix it, where the runtime can name one (§6.3). Boxed, so a
    /// failure stays small enough to pass back up through every frame.
    pub repair: Option<Box<Repair>>,
}

impl RuntimeError {
    /// A failure at `span`, with no output and no repair yet.
    #[must_use]
    pub fn new(error: EvalError, span: Span) -> Self {
        Self {
            error,
            span,
            output: Vec::new(),
            repair: None,
        }
    }

    /// The same failure, with the edit that would fix it.
    #[must_use]
    pub fn with_repair(
        mut self,
        description: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        self.repair = Some(Box::new(Repair {
            description: description.into(),
            span,
            replacement: replacement.into(),
        }));
        self
    }

    /// The failure as a diagnostic, like the checker's: a code, the span that raised
    /// it, its message, and its repair (§6.3).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic {
            code: self.error.code(),
            severity: Severity::Error,
            message: self.error.to_string(),
            span: self.span,
            repair: self.repair.as_deref().cloned(),
        }
    }
}

impl EvalError {
    /// The diagnostic code for this class of failure (a compatibility surface, like
    /// the checker's codes).
    #[must_use]
    pub fn code(&self) -> &'static str {
        use wyrd_syntax::diagnostic::codes;
        match self {
            EvalError::NoSuchMethod { .. } => codes::NO_SUCH_METHOD,
            EvalError::InPlaceOnValue { .. } => codes::IN_PLACE_ON_A_VALUE,
            EvalError::WrappedValue { .. } => codes::WRAPPED_VALUE_USED,
            EvalError::NoSuchField { .. } => codes::NO_SUCH_FIELD,
            EvalError::BadOperands { .. } => codes::BAD_OPERANDS,
            EvalError::Overflow(_) | EvalError::DivisionByZero => codes::ARITHMETIC,
            EvalError::Arity { .. } => codes::ARITY_AT_RUN_TIME,
            EvalError::NoMatchingArm => codes::NO_MATCHING_ARM,
            EvalError::StepLimit(_)
            | EvalError::NativeStepLimit(_)
            | EvalError::StackOverflow(_)
            | EvalError::StackExhausted(_) => codes::RUN_LIMIT,
            EvalError::Denied { .. } => codes::DENIED_AT_RUN_TIME,
            EvalError::Ungranted { .. } => codes::UNGRANTED_CAPABILITY,
            EvalError::NarrowsNothing { .. } => codes::GRANT_NARROWS_NOTHING,
            EvalError::PrincipalRefused(_) => codes::PRINCIPAL_REFUSED,
            EvalError::Escalated { .. } => codes::ACTOR_FAILED,
            EvalError::Hole { .. } => codes::REACHED_HOLE,
            EvalError::PolicyRefused(_) => codes::POLICY_REFUSES_EFFECT,
            EvalError::FlowRefused(_) => codes::FLOW_REFUSED,
            EvalError::FlowDenied(_) => codes::POLICY_REFUSES_FLOW,
            EvalError::DeclassifyRefused(_) => codes::DECLASSIFY_REFUSED,
            EvalError::Unbound(_)
            | EvalError::UnhandledEffect(_)
            | EvalError::EffectOutsideRow { .. }
            | EvalError::ContinuationReused
            | EvalError::Halted(_)
            | EvalError::Unimplemented { .. }
            | EvalError::Other(_) => codes::RUNTIME_ERROR,
        }
    }
}

/// What evaluating an expression comes to: its value, or the failure that stopped it.
pub type EvalResult = Result<Value, RuntimeError>;

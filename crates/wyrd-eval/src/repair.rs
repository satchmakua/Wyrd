//! Repairs for runtime errors (§6.3).
//!
//! The runtime knows what the checker could not: the value a call was made on. So a
//! run that stops names the edit that value calls for — the method of its kind nearest
//! the name used, the method that gives back a changed copy instead of changing a
//! value nothing holds, the way to take a value out of an `Option` or a `Result`.

use wyrd_check::habits;
use wyrd_check::prelude::{self, Receiver};

use crate::stdlib::receiver_of;
use crate::value::{Value, Wrapper, OPTION, RESULT};

/// The method of `kind` that `name` meant, taking `arity` arguments: another language's
/// name for it on that kind (a map's `insert` is `set`), on any kind (`length` is
/// `len`), or a close spelling of one of that kind's methods.
pub(crate) fn nearest_method(kind: Receiver, name: &str, arity: usize) -> Option<&'static str> {
    let of_kind = |m: &&prelude::Method| {
        (m.receiver == kind || m.receiver == Receiver::Any) && m.arity.contains(&arity)
    };
    let has = |wanted: &str| {
        prelude::METHODS
            .iter()
            .filter(of_kind)
            .any(|m| m.name == wanted)
    };
    let named = habits::KIND_METHODS
        .iter()
        .find(|(on, alias)| *on == kind && alias.foreign == name)
        .map(|(_, alias)| alias.wyrd)
        .or_else(|| habits::lookup(habits::METHODS, name));
    if let Some(wyrd) = named.filter(|wyrd| has(wyrd)) {
        return Some(wyrd);
    }
    wyrd_check::closest(
        name,
        prelude::METHODS.iter().filter(of_kind).map(|m| m.name),
    )
}

/// The method that gives back a changed copy where `method` changes its receiver in
/// place: `sort` and `sorted`.
pub(crate) fn copying(method: &str) -> Option<&'static str> {
    match method {
        "sort" => Some("sorted"),
        "reverse" => Some("reversed"),
        _ => None,
    }
}

/// What an `Option` or a `Result` holds.
#[derive(Clone, Copy)]
pub(crate) enum Contents<'v> {
    /// `Some(v)` or `Ok(v)`: the value inside.
    Value(&'v Value),
    /// `None` or `Err(…)`: no value.
    Empty,
}

impl<'v> Contents<'v> {
    /// The value inside, if there is one.
    pub(crate) fn value(self) -> Option<&'v Value> {
        match self {
            Contents::Value(value) => Some(value),
            Contents::Empty => None,
        }
    }
}

/// What `value` holds, if it is an `Option` or a `Result`.
pub(crate) fn contents(value: &Value) -> Option<Contents<'_>> {
    let Value::Variant {
        owner,
        name,
        payload,
    } = value
    else {
        return None;
    };
    match (&**owner, &**name, payload.as_slice()) {
        (OPTION, "Some", [inner]) | (RESULT, "Ok", [inner]) => Some(Contents::Value(inner)),
        (OPTION, "None", _) | (RESULT, "Err", _) => Some(Contents::Empty),
        _ => None,
    }
}

/// Which of the two `value` is.
pub(crate) fn wrapper(value: &Value) -> Wrapper {
    match value {
        Value::Variant { owner, .. } if &**owner == RESULT => Wrapper::Result,
        _ => Wrapper::Option,
    }
}

/// The value as a diagnostic quotes it: short enough to read in one line.
pub(crate) fn quoted(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() <= 40 {
        return text;
    }
    let head: String = text.chars().take(37).collect();
    format!("{head}…")
}

/// The kind a method name belongs to, when exactly one kind of value has it: `lower`
/// is a text's, `len` is not any one kind's.
pub(crate) fn only_kind_with(method: &str) -> Option<Receiver> {
    let mut kinds = prelude::METHODS
        .iter()
        .filter(|m| m.name == method && m.receiver != Receiver::Any)
        .map(|m| m.receiver);
    let first = kinds.next()?;
    kinds.all(|kind| kind == first).then_some(first)
}

/// The value a default of `kind` is written as: what `.unwrap_or(…)` gives when there
/// is nothing inside.
pub(crate) fn zero(kind: Receiver) -> Option<&'static str> {
    Some(match kind {
        Receiver::Int => "0",
        Receiver::Float => "0.0",
        Receiver::Str => "\"\"",
        Receiver::List => "[]",
        Receiver::Map => "Map.new()",
        _ => return None,
    })
}

/// The kind of `value`, as the prelude's methods are keyed.
pub(crate) fn kind_of(value: &Value) -> Option<Receiver> {
    receiver_of(value)
}

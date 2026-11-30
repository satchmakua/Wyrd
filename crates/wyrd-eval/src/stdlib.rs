//! Implementations of the standard prelude. The signatures — names, arities, and
//! which methods mutate — are data in `wyrd_check::prelude`; this module implements
//! exactly those rows, and a test fails the build if the two drift apart.
//!
//! Each dispatcher returns `None` for a method it does not implement and
//! `Some(result)` otherwise, so "no such method" is never confused with "this method
//! failed".
//!
//! Strings index and measure by character, not byte. Results that could exhaust
//! memory (`repeat`, `range`) are bounded and fail with a diagnostic instead —
//! running out of memory would abort the process.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use wyrd_check::prelude::{self, Receiver};

use crate::value::{EvalError, Key, Value, OPTION, RESULT};

type Outcome = Result<Value, EvalError>;

/// The largest string `repeat` will build, in bytes.
const MAX_STRING_BYTES: usize = 256 * 1024 * 1024;
/// The longest list `range` will build.
const MAX_RANGE: i64 = 10_000_000;

fn error(message: impl Into<String>) -> EvalError {
    EvalError::Other(message.into())
}

/// The receiver kind a value presents to method lookup.
pub(crate) fn receiver_of(value: &Value) -> Option<Receiver> {
    Some(match value {
        Value::Str { .. } => Receiver::Str,
        Value::List { .. } => Receiver::List,
        Value::Map { .. } => Receiver::Map,
        Value::Int { .. } => Receiver::Int,
        Value::Float { .. } => Receiver::Float,
        Value::Variant { owner, .. } if &**owner == OPTION => Receiver::Option,
        Value::Variant { owner, .. } if &**owner == RESULT => Receiver::Result,
        Value::Principal { .. } => Receiver::Principal,
        _ => return None,
    })
}

/// The signature row for `value.name(…)`, if the prelude has one.
#[must_use]
pub fn method(value: &Value, name: &str) -> Option<&'static prelude::Method> {
    let kind = receiver_of(value);
    prelude::METHODS
        .iter()
        .find(|m| m.name == name && Some(m.receiver) == kind)
        .or_else(|| {
            prelude::METHODS
                .iter()
                .find(|m| m.name == name && m.receiver == Receiver::Any)
        })
}

/// Methods that take a function argument. They call back into the interpreter, so
/// the interpreter runs them itself.
#[must_use]
pub fn is_higher_order(name: &str) -> bool {
    matches!(name, "map" | "filter" | "any" | "all" | "sorted_by")
}

/// Call a non-mutating method.
#[must_use]
pub fn call_pure(receiver: &Value, name: &str, args: &[Value]) -> Option<Outcome> {
    let specific = match receiver {
        Value::Str { value } => str_method(value, name, args),
        Value::List { items } => list_method(items, name, args),
        Value::Map { entries } => map_method(entries, name, args),
        Value::Int { value } => int_method(*value, name, args),
        Value::Float { value } => float_method(*value, name, args),
        Value::Variant { .. } => variant_method(receiver, name, args),
        _ => None,
    };
    specific.or_else(|| (name == "to_str").then(|| Ok(Value::str(receiver.to_string()))))
}

/// Call a method that modifies its receiver in place. Copy-on-write means the write
/// copies a shared collection once; an unshared one is updated without copying.
#[must_use]
pub fn call_mutating(receiver: &mut Value, name: &str, args: &[Value]) -> Option<Outcome> {
    match receiver {
        Value::List { items } => list_mutate(Arc::make_mut(items), name, args),
        Value::Map { entries } => map_mutate(Arc::make_mut(entries), name, args),
        _ => None,
    }
}

/// Call a prelude function by its path (`range`, `json.parse`, `Map.new`).
#[must_use]
pub fn call_function(path: &str, args: &[Value]) -> Option<Outcome> {
    Some(match (path, args) {
        ("range", [end]) => int(end, "range").and_then(|end| range(0, end)),
        ("range", [start, end]) => int(start, "range")
            .and_then(|start| int(end, "range").and_then(|end| range(start, end))),
        ("Map.new", []) => Ok(Value::map(BTreeMap::new())),
        ("Map.from", [pairs]) => map_from(pairs),
        ("json.parse", [text]) => text_arg(text, "json.parse").map(json_parse),
        ("json.stringify", [value]) => json_text(value, false),
        ("json.pretty", [value]) => json_text(value, true),
        ("wyrd.check", [source]) => text_arg(source, "wyrd.check").map(crate::toolchain::check),
        ("wyrd.hash", [text]) => text_arg(text, "wyrd.hash").map(crate::toolchain::hash),
        ("wyrd.run", [source, entry]) => text_arg(source, "wyrd.run").and_then(|source| {
            text_arg(entry, "wyrd.run").map(|entry| crate::toolchain::run(source, entry))
        }),
        _ => return crate::actors::supervisor(path, args),
    })
}

// --- Argument helpers -------------------------------------------------------------

fn int(value: &Value, what: &str) -> Result<i64, EvalError> {
    value
        .as_int()
        .ok_or_else(|| error(format!("`{what}` needs an Int, got {}", value.type_name())))
}

fn text_arg<'v>(value: &'v Value, what: &str) -> Result<&'v str, EvalError> {
    value
        .as_str()
        .ok_or_else(|| error(format!("`{what}` needs a Str, got {}", value.type_name())))
}

fn key(value: &Value) -> Result<Key, EvalError> {
    Key::from_value(value).ok_or_else(|| {
        error(format!(
            "map keys must be Bool, Int, or Str, got {}",
            value.type_name()
        ))
    })
}

fn len_value(len: usize) -> Value {
    Value::int(i64::try_from(len).unwrap_or(i64::MAX))
}

/// A position within `0..=len`, as an index.
fn bound(value: &Value, len: usize, what: &str) -> Result<usize, EvalError> {
    let n = int(value, what)?;
    usize::try_from(n)
        .ok()
        .filter(|&i| i <= len)
        .ok_or_else(|| error(format!("`{what}`: position {n} is outside 0..={len}")))
}

/// An index of an existing item, within `0..len`.
fn index(value: &Value, len: usize, what: &str) -> Result<usize, EvalError> {
    let n = int(value, what)?;
    usize::try_from(n).ok().filter(|&i| i < len).ok_or_else(|| {
        error(format!(
            "`{what}`: index {n} is out of range for length {len}"
        ))
    })
}

/// `start` and optional `end` positions for a slice of something `len` long.
fn span(args: &[Value], len: usize, what: &str) -> Result<(usize, usize), EvalError> {
    let start = bound(&args[0], len, what)?;
    let end = match args.get(1) {
        Some(end) => bound(end, len, what)?,
        None => len,
    };
    if start > end {
        return Err(error(format!("`{what}`: start {start} is after end {end}")));
    }
    Ok((start, end))
}

// --- Str --------------------------------------------------------------------------

fn str_method(s: &str, name: &str, args: &[Value]) -> Option<Outcome> {
    let strs = |parts: Vec<&str>| Value::list(parts.into_iter().map(Value::str).collect());
    Some(match (name, args) {
        ("len", []) => Ok(len_value(s.chars().count())),
        ("is_empty", []) => Ok(Value::bool(s.is_empty())),
        ("upper", []) => Ok(Value::str(s.to_uppercase())),
        ("lower", []) => Ok(Value::str(s.to_lowercase())),
        ("trim", []) => Ok(Value::str(s.trim())),
        ("split", [sep]) => text_arg(sep, "split").and_then(|sep| {
            if sep.is_empty() {
                Err(error("`split` needs a non-empty separator (use `chars`)"))
            } else {
                Ok(strs(s.split(sep).collect()))
            }
        }),
        ("lines", []) => Ok(strs(s.lines().collect())),
        ("words", []) => Ok(strs(s.split_whitespace().collect())),
        ("chars", []) => Ok(Value::list(
            s.chars().map(|c| Value::str(c.to_string())).collect(),
        )),
        ("contains", [sub]) => text_arg(sub, "contains").map(|sub| Value::bool(s.contains(sub))),
        ("starts_with", [p]) => text_arg(p, "starts_with").map(|p| Value::bool(s.starts_with(p))),
        ("ends_with", [p]) => text_arg(p, "ends_with").map(|p| Value::bool(s.ends_with(p))),
        ("find", [sub]) => text_arg(sub, "find")
            .map(|sub| Value::option(s.find(sub).map(|byte| len_value(s[..byte].chars().count())))),
        ("replace", [from, to]) => text_arg(from, "replace").and_then(|from| {
            let to = text_arg(to, "replace")?;
            if from.is_empty() {
                return Err(error("`replace` needs a non-empty pattern"));
            }
            Ok(Value::str(s.replace(from, to)))
        }),
        ("repeat", [n]) => int(n, "repeat").and_then(|n| {
            let n = usize::try_from(n).map_err(|_| error("`repeat` needs a count >= 0"))?;
            if s.len().saturating_mul(n) > MAX_STRING_BYTES {
                return Err(error("`repeat` would build a string over 256 MiB"));
            }
            Ok(Value::str(s.repeat(n)))
        }),
        ("slice", [_] | [_, _]) => {
            let count = s.chars().count();
            span(args, count, "slice").map(|(start, end)| {
                Value::str(s.chars().skip(start).take(end - start).collect::<String>())
            })
        }
        ("to_int", []) => Ok(Value::option(s.parse::<i64>().ok().map(Value::int))),
        ("to_float", []) => Ok(Value::option(
            s.parse::<f64>().ok().map(|value| Value::Float { value }),
        )),
        _ => return None,
    })
}

// --- List -------------------------------------------------------------------------

fn list_method(items: &Arc<Vec<Value>>, name: &str, args: &[Value]) -> Option<Outcome> {
    let position = |needle: &Value| items.iter().position(|item| item == needle);
    Some(match (name, args) {
        ("len", []) => Ok(len_value(items.len())),
        ("is_empty", []) => Ok(Value::bool(items.is_empty())),
        ("get", [i]) => int(i, "get")
            .map(|i| Value::option(usize::try_from(i).ok().and_then(|i| items.get(i)).cloned())),
        ("first", []) => Ok(Value::option(items.first().cloned())),
        ("last", []) => Ok(Value::option(items.last().cloned())),
        ("contains", [x]) => Ok(Value::bool(position(x).is_some())),
        ("index_of", [x]) => Ok(Value::option(position(x).map(len_value))),
        ("join", [sep]) => text_arg(sep, "join").map(|sep| {
            let parts: Vec<String> = items.iter().map(ToString::to_string).collect();
            Value::str(parts.join(sep))
        }),
        ("slice", [_] | [_, _]) => span(args, items.len(), "slice")
            .map(|(start, end)| Value::list(items[start..end].to_vec())),
        ("take", [n]) => int(n, "take").map(|n| {
            let n = usize::try_from(n).unwrap_or(0).min(items.len());
            Value::list(items[..n].to_vec())
        }),
        ("skip", [n]) => int(n, "skip").map(|n| {
            let n = usize::try_from(n).unwrap_or(0).min(items.len());
            Value::list(items[n..].to_vec())
        }),
        ("sorted", []) => {
            let mut sorted = items.to_vec();
            sort(&mut sorted).map(|()| Value::list(sorted))
        }
        ("reversed", []) => Ok(Value::list(items.iter().rev().cloned().collect())),
        ("sum", []) => sum(items),
        ("min", []) => extreme(items, Ordering::Less),
        ("max", []) => extreme(items, Ordering::Greater),
        _ => return None,
    })
}

fn list_mutate(items: &mut Vec<Value>, name: &str, args: &[Value]) -> Option<Outcome> {
    Some(match (name, args) {
        ("push", [x]) => {
            items.push(x.clone());
            Ok(Value::Unit)
        }
        ("pop", []) => Ok(Value::option(items.pop())),
        ("insert", [i, x]) => bound(i, items.len(), "insert").map(|i| {
            items.insert(i, x.clone());
            Value::Unit
        }),
        ("remove", [i]) => index(i, items.len(), "remove").map(|i| items.remove(i)),
        ("set", [i, x]) => index(i, items.len(), "set").map(|i| {
            items[i] = x.clone();
            Value::Unit
        }),
        ("extend", [other]) => match other {
            Value::List { items: more } => {
                items.extend(more.iter().cloned());
                Ok(Value::Unit)
            }
            v => Err(error(format!(
                "`extend` needs a List, got {}",
                v.type_name()
            ))),
        },
        ("sort", []) => sort(items).map(|()| Value::Unit),
        ("reverse", []) => {
            items.reverse();
            Ok(Value::Unit)
        }
        ("clear", []) => {
            items.clear();
            Ok(Value::Unit)
        }
        _ => return None,
    })
}

/// The order `sort` uses. Only values of one kind compare: numbers with numbers of the
/// same type, strings with strings, lists element by element. Anything else is an
/// error rather than an arbitrary order.
///
/// # Errors
///
/// When the two values have no defined order.
pub fn compare(a: &Value, b: &Value) -> Result<Ordering, EvalError> {
    match (a, b) {
        (Value::Int { value: x }, Value::Int { value: y }) => Ok(x.cmp(y)),
        (Value::Float { value: x }, Value::Float { value: y }) => Ok(x.total_cmp(y)),
        (Value::Str { value: x }, Value::Str { value: y }) => Ok(x.cmp(y)),
        (Value::Bool { value: x }, Value::Bool { value: y }) => Ok(x.cmp(y)),
        (Value::List { items: x }, Value::List { items: y }) => {
            for (p, q) in x.iter().zip(y.iter()) {
                let ord = compare(p, q)?;
                if ord != Ordering::Equal {
                    return Ok(ord);
                }
            }
            Ok(x.len().cmp(&y.len()))
        }
        _ => Err(error(format!(
            "cannot order {} against {}",
            a.type_name(),
            b.type_name()
        ))),
    }
}

/// Sort by [`compare`], reporting the first pair that has no order. Stable.
///
/// # Errors
///
/// When some pair of items has no defined order.
pub fn sort(items: &mut [Value]) -> Result<(), EvalError> {
    sort_keyed(items, |v| v)
}

/// Sort `items` by a key projected from each, reporting the first unorderable pair.
///
/// # Errors
///
/// When some pair of keys has no defined order.
pub fn sort_keyed<T>(items: &mut [T], key: impl Fn(&T) -> &Value) -> Result<(), EvalError> {
    let mut failure = None;
    items.sort_by(|a, b| {
        compare(key(a), key(b)).unwrap_or_else(|e| {
            failure.get_or_insert(e);
            Ordering::Equal
        })
    });
    failure.map_or(Ok(()), Err)
}

fn sum(items: &[Value]) -> Outcome {
    match items.first() {
        None | Some(Value::Int { .. }) => {
            let mut total: i64 = 0;
            for item in items {
                let n = item
                    .as_int()
                    .ok_or_else(|| error(format!("`sum` of Int met a {}", item.type_name())))?;
                total = total.checked_add(n).ok_or(EvalError::Overflow("+"))?;
            }
            Ok(Value::int(total))
        }
        Some(Value::Float { .. }) => {
            let mut total = 0.0;
            for item in items {
                let Value::Float { value } = item else {
                    return Err(error(format!("`sum` of Float met a {}", item.type_name())));
                };
                total += value;
            }
            Ok(Value::Float { value: total })
        }
        Some(other) => Err(error(format!("cannot sum a list of {}", other.type_name()))),
    }
}

fn extreme(items: &[Value], wanted: Ordering) -> Outcome {
    let mut best: Option<&Value> = None;
    for item in items {
        best = Some(match best {
            Some(current) if compare(item, current)? != wanted => current,
            _ => item,
        });
    }
    Ok(Value::option(best.cloned()))
}

// --- Map --------------------------------------------------------------------------

fn map_method(entries: &BTreeMap<Key, Value>, name: &str, args: &[Value]) -> Option<Outcome> {
    Some(match (name, args) {
        ("len", []) => Ok(len_value(entries.len())),
        ("is_empty", []) => Ok(Value::bool(entries.is_empty())),
        ("get", [k]) => key(k).map(|k| Value::option(entries.get(&k).cloned())),
        ("get_or", [k, default]) => {
            key(k).map(|k| entries.get(&k).cloned().unwrap_or_else(|| default.clone()))
        }
        ("contains", [k]) => key(k).map(|k| Value::bool(entries.contains_key(&k))),
        ("keys", []) => Ok(Value::list(entries.keys().map(Key::to_value).collect())),
        ("values", []) => Ok(Value::list(entries.values().cloned().collect())),
        ("entries", []) => Ok(Value::list(
            entries
                .iter()
                .map(|(k, v)| Value::list(vec![k.to_value(), v.clone()]))
                .collect(),
        )),
        _ => return None,
    })
}

fn map_mutate(entries: &mut BTreeMap<Key, Value>, name: &str, args: &[Value]) -> Option<Outcome> {
    Some(match (name, args) {
        ("set", [k, v]) => key(k).map(|k| {
            entries.insert(k, v.clone());
            Value::Unit
        }),
        ("remove", [k]) => key(k).map(|k| Value::option(entries.remove(&k))),
        ("clear", []) => {
            entries.clear();
            Ok(Value::Unit)
        }
        _ => return None,
    })
}

fn map_from(pairs: &Value) -> Outcome {
    let Value::List { items } = pairs else {
        return Err(error("`Map.from` needs a list of [key, value] pairs"));
    };
    let mut entries = BTreeMap::new();
    for pair in items.iter() {
        match pair {
            Value::List { items: kv } if kv.len() == 2 => {
                entries.insert(key(&kv[0])?, kv[1].clone());
            }
            other => {
                return Err(error(format!(
                    "`Map.from` needs [key, value] pairs, got {other}"
                )))
            }
        }
    }
    Ok(Value::map(entries))
}

// --- Numbers ----------------------------------------------------------------------

fn int_method(n: i64, name: &str, args: &[Value]) -> Option<Outcome> {
    Some(match (name, args) {
        ("abs", []) => n
            .checked_abs()
            .map(Value::int)
            .ok_or(EvalError::Overflow("abs")),
        ("min", [m]) => int(m, "min").map(|m| Value::int(n.min(m))),
        ("max", [m]) => int(m, "max").map(|m| Value::int(n.max(m))),
        ("pow", [e]) => int(e, "pow").and_then(|e| {
            let e = u32::try_from(e).map_err(|_| error("`pow` needs an exponent >= 0"))?;
            n.checked_pow(e)
                .map(Value::int)
                .ok_or(EvalError::Overflow("pow"))
        }),
        // Above 2^53 the nearest float is used, as in every language with f64.
        #[allow(clippy::cast_precision_loss)]
        ("to_float", []) => Ok(Value::Float { value: n as f64 }),
        _ => return None,
    })
}

/// A whole-valued float as an Int, refusing NaN, infinities, and out-of-range values.
fn float_to_int(f: f64) -> Outcome {
    // `i64::MIN` is exactly -2^63; 2^63 itself is just past `i64::MAX`.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if f.is_finite() && (-LIMIT..LIMIT).contains(&f) {
        #[allow(clippy::cast_possible_truncation)]
        Ok(Value::int(f as i64))
    } else {
        Err(error(format!("{f} does not fit in an Int")))
    }
}

fn float_method(f: f64, name: &str, args: &[Value]) -> Option<Outcome> {
    let other = |v: &Value, what: &str| match v {
        Value::Float { value } => Ok(*value),
        v => Err(error(format!(
            "`{what}` needs a Float, got {}",
            v.type_name()
        ))),
    };
    Some(match (name, args) {
        ("abs", []) => Ok(Value::Float { value: f.abs() }),
        ("floor", []) => float_to_int(f.floor()),
        ("ceil", []) => float_to_int(f.ceil()),
        ("round", []) => float_to_int(f.round()),
        ("sqrt", []) => Ok(Value::Float { value: f.sqrt() }),
        ("min", [m]) => other(m, "min").map(|m| Value::Float { value: f.min(m) }),
        ("max", [m]) => other(m, "max").map(|m| Value::Float { value: f.max(m) }),
        _ => return None,
    })
}

// --- Option / Result --------------------------------------------------------------

fn variant_method(value: &Value, name: &str, args: &[Value]) -> Option<Outcome> {
    let Value::Variant {
        owner,
        name: variant,
        payload,
    } = value
    else {
        return None;
    };
    let inner = || payload.first().cloned().unwrap_or(Value::Unit);
    let is = |which: &str| Ok(Value::bool(&**variant == which));
    Some(match (&**owner, name, args) {
        (OPTION, "is_some", []) => is("Some"),
        (OPTION, "is_none", []) => is("None"),
        (OPTION | RESULT, "unwrap_or", [default]) => {
            if matches!(&**variant, "Some" | "Ok") {
                Ok(inner())
            } else {
                Ok(default.clone())
            }
        }
        (OPTION, "unwrap", []) => match &**variant {
            "Some" => Ok(inner()),
            _ => Err(error("called `unwrap` on None")),
        },
        (RESULT, "is_ok", []) => is("Ok"),
        (RESULT, "is_err", []) => is("Err"),
        (RESULT, "unwrap", []) => match &**variant {
            "Ok" => Ok(inner()),
            _ => Err(error(format!("called `unwrap` on Err({})", inner()))),
        },
        (RESULT, "ok", []) => Ok(Value::option((&**variant == "Ok").then(inner))),
        (RESULT, "err", []) => Ok(Value::option((&**variant == "Err").then(inner))),
        _ => return None,
    })
}

// --- Functions --------------------------------------------------------------------

fn range(start: i64, end: i64) -> Outcome {
    let len = end.saturating_sub(start).max(0);
    if len > MAX_RANGE {
        return Err(error(format!(
            "`range` would build {len} items (the limit is {MAX_RANGE}); count with a `while` loop instead"
        )));
    }
    Ok(Value::list((start..end).map(Value::int).collect()))
}

/// JSON text to a value: objects become maps with string keys, arrays lists, `null`
/// `None`, and numbers Int when they are whole and fit, Float otherwise. Malformed text
/// is an ordinary `Err`, not a runtime failure — bad input is something a program
/// should be able to handle.
fn json_parse(text: &str) -> Value {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(json) => Value::ok(from_json(json)),
        Err(e) => Value::err(Value::str(format!("invalid JSON: {e}"))),
    }
}

fn from_json(json: serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::none(),
        serde_json::Value::Bool(b) => Value::bool(b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::int(i),
            None => Value::Float {
                value: n.as_f64().unwrap_or(f64::NAN),
            },
        },
        serde_json::Value::String(s) => Value::str(s),
        serde_json::Value::Array(items) => Value::list(items.into_iter().map(from_json).collect()),
        serde_json::Value::Object(fields) => Value::map(
            fields
                .into_iter()
                .map(|(k, v)| (Key::Str(k.into()), from_json(v)))
                .collect(),
        ),
    }
}

/// A value as compact JSON text: what a request sends for a map or a list.
pub(crate) fn json_of(value: &Value) -> Result<String, EvalError> {
    serde_json::to_string(&to_json(value)?)
        .map_err(|e| error(format!("cannot encode as JSON: {e}")))
}

fn json_text(value: &Value, pretty: bool) -> Outcome {
    let json = to_json(value)?;
    let text = if pretty {
        serde_json::to_string_pretty(&json)
    } else {
        serde_json::to_string(&json)
    };
    text.map(Value::str)
        .map_err(|e| error(format!("cannot encode as JSON: {e}")))
}

/// A value as JSON. Records and maps become objects (keys in sorted order), `None`
/// becomes `null` and `Some(v)` just `v`; other variants become `"Name"` without a
/// payload, `{"Name": v}` with one value, and `{"Name": [v, …]}` with several.
fn to_json(value: &Value) -> Result<serde_json::Value, EvalError> {
    use serde_json::Value as J;
    Ok(match value {
        Value::Unit => J::Null,
        Value::Bool { value } => J::Bool(*value),
        Value::Int { value } => J::from(*value),
        Value::Float { value } => serde_json::Number::from_f64(*value)
            .map(J::Number)
            .ok_or_else(|| error(format!("{value} has no JSON form")))?,
        Value::Str { value } => J::String(value.to_string()),
        Value::List { items } => J::Array(items.iter().map(to_json).collect::<Result<_, _>>()?),
        Value::Map { entries } => {
            let mut object = serde_json::Map::new();
            for (k, v) in entries.iter() {
                let name = match k {
                    Key::Str(s) => s.to_string(),
                    Key::Int(i) => i.to_string(),
                    Key::Bool(b) => b.to_string(),
                };
                object.insert(name, to_json(v)?);
            }
            J::Object(object)
        }
        Value::Record { fields, .. } => {
            let mut object = serde_json::Map::new();
            for (name, v) in fields.iter() {
                object.insert(name.to_string(), to_json(v)?);
            }
            J::Object(object)
        }
        Value::Variant {
            owner,
            name,
            payload,
        } => match (&**owner, &**name, payload.as_slice()) {
            (OPTION, "None", _) => J::Null,
            (OPTION, "Some", [inner]) => to_json(inner)?,
            (_, name, []) => J::String(name.to_string()),
            (_, name, [inner]) => {
                J::Object([(name.to_string(), to_json(inner)?)].into_iter().collect())
            }
            (_, name, many) => J::Object(
                [(
                    name.to_string(),
                    J::Array(many.iter().map(to_json).collect::<Result<_, _>>()?),
                )]
                .into_iter()
                .collect(),
            ),
        },
        // A labeled value's JSON is the value's: what reads it carries the labels (M31).
        Value::Labeled { value, .. } => to_json(value)?,
        Value::Fn { .. }
        | Value::Closure { .. }
        | Value::Capability { .. }
        | Value::Principal { .. }
        | Value::Actor { .. } => {
            return Err(error(format!("a {} has no JSON form", value.type_name())))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value of each receiver kind, for exercising every prelude row.
    fn sample(receiver: Receiver) -> Value {
        match receiver {
            Receiver::Str | Receiver::Any => Value::str("a b"),
            Receiver::List => Value::list(vec![Value::int(2), Value::int(1)]),
            Receiver::Map => Value::map(BTreeMap::from([(Key::Int(1), Value::int(2))])),
            Receiver::Int => Value::int(3),
            Receiver::Float => Value::Float { value: 2.5 },
            Receiver::Option => Value::some(Value::int(1)),
            Receiver::Result => Value::ok(Value::int(1)),
            Receiver::Principal => Value::Principal {
                principal: wyrd_store::Principal::parse("human:operator").unwrap(),
            },
        }
    }

    #[test]
    fn every_prelude_method_is_implemented() {
        for m in prelude::METHODS {
            for &arity in m.arity {
                let mut receiver = sample(m.receiver);
                let args = vec![Value::int(0); arity];
                let implemented = if is_higher_order(m.name) {
                    true // run by the interpreter, which needs a function to call
                } else if m.receiver == Receiver::Principal {
                    // Run by the interpreter, which keeps the revocations; the
                    // interpreter's own tests call each of these.
                    true
                } else if m.mutating {
                    call_mutating(&mut receiver, m.name, &args).is_some()
                } else {
                    call_pure(&receiver, m.name, &args).is_some()
                };
                assert!(
                    implemented,
                    "{:?}.{}/{arity} has a signature but no implementation",
                    m.receiver, m.name
                );
            }
        }
    }

    #[test]
    fn every_prelude_function_is_implemented() {
        for f in prelude::FUNCTIONS {
            for &arity in f.arity {
                let args = vec![Value::int(1); arity];
                assert!(
                    call_function(f.path, &args).is_some(),
                    "{}/{arity} has a signature but no implementation",
                    f.path
                );
            }
        }
    }

    #[test]
    fn json_round_trips_through_values() {
        let text = r#"{"name":"pdx","temps":[1,2.5,-3],"ok":true,"none":null}"#;
        let Value::Variant { name, payload, .. } = json_parse(text) else {
            panic!("expected a Result")
        };
        assert_eq!(&*name, "Ok");
        let back = json_text(&payload[0], false).unwrap();
        assert_eq!(
            back,
            Value::str(r#"{"name":"pdx","none":null,"ok":true,"temps":[1,2.5,-3]}"#)
        );
    }

    #[test]
    fn malformed_json_is_an_err_value_not_a_failure() {
        let Value::Variant { name, payload, .. } = json_parse("{\"a\": ") else {
            panic!("expected a Result")
        };
        assert_eq!(&*name, "Err");
        assert!(payload[0].to_string().starts_with("invalid JSON"));
    }

    #[test]
    fn sorting_mixed_kinds_is_an_error() {
        let mut items = vec![Value::int(1), Value::str("a")];
        assert!(sort(&mut items).is_err());
        let mut items = vec![Value::int(3), Value::int(1), Value::int(2)];
        sort(&mut items).unwrap();
        assert_eq!(items, vec![Value::int(1), Value::int(2), Value::int(3)]);
    }

    #[test]
    fn strings_count_characters_not_bytes() {
        let s = Value::str("héllo");
        assert_eq!(call_pure(&s, "len", &[]), Some(Ok(Value::int(5))));
        assert_eq!(
            call_pure(&s, "slice", &[Value::int(1), Value::int(3)]),
            Some(Ok(Value::str("él")))
        );
        assert_eq!(
            call_pure(&s, "find", &[Value::str("l")]),
            Some(Ok(Value::some(Value::int(2))))
        );
    }

    #[test]
    fn huge_results_are_refused_not_attempted() {
        assert!(call_function("range", &[Value::int(i64::MAX)])
            .unwrap()
            .is_err());
        assert!(
            call_pure(&Value::str("xx"), "repeat", &[Value::int(i64::MAX)])
                .unwrap()
                .is_err()
        );
    }
}

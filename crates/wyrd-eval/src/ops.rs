//! Pure operations on values: literals, operators, and pattern matching.
//!
//! Nothing here touches the interpreter's state, which keeps the arithmetic rules in
//! one place and testable on their own.

use std::sync::Arc;

use wyrd_syntax::ast::{BinOp, Lit, Pattern, UnOp};

use crate::value::{EvalError, Key, Value};

/// The value of a literal.
///
/// # Errors
///
/// An integer literal that does not fit in 64 bits is an error, never a silent zero.
pub fn literal(lit: &Lit) -> Result<Value, EvalError> {
    Ok(match lit {
        Lit::Int { text } => {
            Value::int(text.replace('_', "").parse().map_err(|_| {
                EvalError::Other(format!("integer literal `{text}` is out of range"))
            })?)
        }
        Lit::Float { text } => Value::Float {
            value: text
                .replace('_', "")
                .parse()
                .map_err(|_| EvalError::Other(format!("`{text}` is not a valid float")))?,
        },
        Lit::Str { value } => Value::str(value.as_str()),
        Lit::Bool { value } => Value::bool(*value),
        Lit::Unit => Value::Unit,
    })
}

/// A prefix operator.
///
/// # Errors
///
/// A type mismatch, or negating `i64::MIN`.
pub fn unary(op: UnOp, value: Value) -> Result<Value, EvalError> {
    match (op, &value) {
        (UnOp::Neg, Value::Int { value }) => value
            .checked_neg()
            .map(Value::int)
            .ok_or(EvalError::Overflow("-")),
        (UnOp::Neg, Value::Float { value }) => Ok(Value::Float { value: -value }),
        (UnOp::Not, Value::Bool { value }) => Ok(Value::bool(!value)),
        // References are transparent in the interpreter: there is no separate runtime
        // representation for a borrow.
        (UnOp::Ref | UnOp::RefMut, _) => Ok(value),
        _ => Err(EvalError::Other(format!(
            "cannot apply this operator to {}",
            value.type_name()
        ))),
    }
}

fn bad_operands(op: BinOp, l: &Value, r: &Value) -> EvalError {
    EvalError::BadOperands {
        op: op.symbol().to_string(),
        lhs: l.type_name().to_string(),
        rhs: r.type_name().to_string(),
    }
}

/// A binary operator other than the short-circuiting `&&` / `||`, which the
/// interpreter evaluates itself.
///
/// Integer arithmetic is **checked**: overflow and division by zero are errors, never
/// a silently wrapped value. A program that is wrong should fail where it went wrong.
///
/// # Errors
///
/// A type mismatch, overflow, or division by zero.
pub fn binary(op: BinOp, l: &Value, r: &Value) -> Result<Value, EvalError> {
    use BinOp::{Add, And, Concat, Div, Eq, Ge, Gt, Le, Lt, Mul, Ne, Or, Rem, Sub};
    match op {
        Eq => Ok(Value::bool(l == r)),
        Ne => Ok(Value::bool(l != r)),
        Concat => Ok(concat(l, r)),
        Lt | Gt | Le | Ge => {
            let ord = match (l, r) {
                (Value::Int { value: a }, Value::Int { value: b }) => a.partial_cmp(b),
                (Value::Float { value: a }, Value::Float { value: b }) => a.partial_cmp(b),
                (Value::Str { value: a }, Value::Str { value: b }) => a.partial_cmp(b),
                _ => return Err(bad_operands(op, l, r)),
            };
            let Some(ord) = ord else {
                return Ok(Value::bool(false)); // NaN compares false
            };
            Ok(Value::bool(match op {
                Lt => ord.is_lt(),
                Gt => ord.is_gt(),
                Le => ord.is_le(),
                _ => ord.is_ge(),
            }))
        }
        Add | Sub | Mul | Div | Rem => match (l, r) {
            (Value::Int { value: a }, Value::Int { value: b }) => int_arith(op, *a, *b),
            (Value::Float { value: a }, Value::Float { value: b }) => Ok(Value::Float {
                value: match op {
                    Add => a + b,
                    Sub => a - b,
                    Mul => a * b,
                    Div => a / b,
                    _ => a % b,
                },
            }),
            _ => Err(bad_operands(op, l, r)),
        },
        And | Or => Err(bad_operands(op, l, r)),
    }
}

fn int_arith(op: BinOp, a: i64, b: i64) -> Result<Value, EvalError> {
    if matches!(op, BinOp::Div | BinOp::Rem) && b == 0 {
        return Err(EvalError::DivisionByZero);
    }
    let result = match op {
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => a.checked_mul(b),
        BinOp::Div => a.checked_div(b),
        _ => a.checked_rem(b),
    };
    result
        .map(Value::int)
        .ok_or(EvalError::Overflow(op.symbol()))
}

/// `++`: two lists concatenate; anything else renders both sides as text, so
/// `"n = " ++ 7` works without a conversion.
#[must_use]
pub fn concat(l: &Value, r: &Value) -> Value {
    match (l, r) {
        (Value::List { items: a }, Value::List { items: b }) => {
            let mut items = Vec::with_capacity(a.len() + b.len());
            items.extend(a.iter().cloned());
            items.extend(b.iter().cloned());
            Value::list(items)
        }
        _ => Value::str(format!("{l}{r}")),
    }
}

/// `+=` / `-=`. Like `+`, except that `+=` also appends a string or list in place —
/// the one place where reaching for `+` on text is unambiguous.
///
/// # Errors
///
/// As for [`binary`].
pub fn compound(op: BinOp, current: &Value, operand: &Value) -> Result<Value, EvalError> {
    match (op, current, operand) {
        (BinOp::Add, Value::Str { .. }, Value::Str { .. })
        | (BinOp::Add, Value::List { .. }, Value::List { .. }) => Ok(concat(current, operand)),
        _ => binary(op, current, operand),
    }
}

/// Whether a pattern identifier binds a name (lowercase or `_`-prefixed) rather than
/// naming a variant. Shared with the checker's reading of patterns.
#[must_use]
pub fn is_binding_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
}

/// Match `value` against `pattern`, pushing any bindings onto `out`.
#[must_use]
pub fn matches(pattern: &Pattern, value: &Value, out: &mut Vec<(String, Value)>) -> bool {
    // A labeled value matches as the value beneath it does, and what a pattern binds
    // from it carries its labels (M31).
    if let Value::Labeled { labels, value } = value {
        let from = out.len();
        if !matches(pattern, value, out) {
            return false;
        }
        for (_, bound) in &mut out[from..] {
            *bound = std::mem::replace(bound, Value::Unit).labeled(labels);
        }
        return true;
    }
    match pattern {
        Pattern::Wildcard { .. } => true,
        Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
            out.push((ident.text.clone(), value.clone()));
            true
        }
        // A capitalised name is a payload-free variant: `None`, `Low`.
        Pattern::Ident { ident, .. } => matches!(
            value,
            Value::Variant { name, payload, .. } if **name == *ident.text && payload.is_empty()
        ),
        Pattern::Lit { value: lit, .. } => literal(lit).is_ok_and(|lit| lit == *value),
        Pattern::Ctor { path, args, .. } => {
            let Value::Variant {
                owner,
                name,
                payload,
            } = value
            else {
                return false;
            };
            let Some(last) = path.segments.last() else {
                return false;
            };
            // `Risk.Low` must name the right enum as well as the right variant.
            let owner_ok = match path.segments.as_slice() {
                [qualifier, _] => *qualifier.text == **owner,
                _ => true,
            };
            owner_ok
                && **name == *last.text
                && payload.len() == args.len()
                && args
                    .iter()
                    .zip(payload.iter())
                    .all(|(p, v)| matches(p, v, out))
        }
    }
}

/// The items of a value a `for` loop can walk: a list's items, a map's keys (in key
/// order), or a string's characters.
#[must_use]
pub fn iteration_items(value: &Value) -> Option<Arc<Vec<Value>>> {
    match value {
        Value::List { items } => Some(Arc::clone(items)),
        Value::Map { entries } => Some(Arc::new(entries.keys().map(Key::to_value).collect())),
        Value::Str { value } => Some(Arc::new(
            value.chars().map(|c| Value::str(c.to_string())).collect(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_arithmetic_is_checked() {
        assert_eq!(
            binary(BinOp::Add, &Value::int(i64::MAX), &Value::int(1)),
            Err(EvalError::Overflow("+"))
        );
        assert_eq!(
            binary(BinOp::Div, &Value::int(1), &Value::int(0)),
            Err(EvalError::DivisionByZero)
        );
        assert_eq!(
            binary(BinOp::Rem, &Value::int(i64::MIN), &Value::int(-1)),
            Err(EvalError::Overflow("%"))
        );
        assert_eq!(
            unary(UnOp::Neg, Value::int(i64::MIN)),
            Err(EvalError::Overflow("-"))
        );
        assert_eq!(
            binary(BinOp::Mul, &Value::int(6), &Value::int(7)),
            Ok(Value::int(42))
        );
    }

    #[test]
    fn mixing_int_and_float_is_an_error_not_a_coercion() {
        assert!(binary(BinOp::Add, &Value::int(1), &Value::Float { value: 1.5 }).is_err());
    }

    #[test]
    fn concat_joins_lists_and_renders_everything_else() {
        let joined = concat(
            &Value::list(vec![Value::int(1)]),
            &Value::list(vec![Value::int(2)]),
        );
        assert_eq!(joined, Value::list(vec![Value::int(1), Value::int(2)]));
        assert_eq!(
            concat(&Value::str("n = "), &Value::int(7)),
            Value::str("n = 7")
        );
    }

    #[test]
    fn compound_add_appends_text() {
        assert_eq!(
            compound(BinOp::Add, &Value::str("ab"), &Value::str("c")),
            Ok(Value::str("abc"))
        );
        assert!(compound(BinOp::Sub, &Value::str("ab"), &Value::str("c")).is_err());
    }
}

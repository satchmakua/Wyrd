//! Runtime values and errors.

use std::fmt;

use serde::Serialize;
use thiserror::Error;
use wyrd_syntax::Span;

/// A runtime value.
///
/// The subset the M4 interpreter evaluates: scalars, strings, and lists. Structs,
/// enums, and closures arrive with the type checker that can describe them.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Value {
    Unit,
    Bool {
        value: bool,
    },
    Int {
        value: i64,
    },
    Float {
        value: f64,
    },
    Str {
        value: String,
    },
    List {
        items: Vec<Value>,
    },
    /// A reference to a top-level function, so a function can be passed as an
    /// argument (`with_seed(roll)`) — the shape §9.3's `with_seed` example needs.
    Fn {
        name: String,
    },
    /// A **capability**: authority as a value (§9.4). The value is only a handle; the
    /// authority itself lives in the broker, which is what makes attenuation,
    /// metering, and revocation enforceable rather than advisory.
    Capability {
        name: String,
        id: usize,
    },
}

impl Value {
    /// A short type name, for diagnostics.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Unit => "Unit",
            Value::Bool { .. } => "Bool",
            Value::Int { .. } => "Int",
            Value::Float { .. } => "Float",
            Value::Str { .. } => "Str",
            Value::List { .. } => "List",
            Value::Fn { .. } => "Fn",
            Value::Capability { .. } => "Capability",
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Unit => f.write_str("()"),
            Value::Bool { value } => write!(f, "{value}"),
            Value::Int { value } => write!(f, "{value}"),
            // `{}` on f64 already round-trips shortest-form in Rust.
            Value::Float { value } => write!(f, "{value}"),
            Value::Str { value } => f.write_str(value),
            Value::Fn { name } => write!(f, "<fn {name}>"),
            Value::Capability { name, id } => write!(f, "<cap {name}#{id}>"),
            Value::List { items } => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
        }
    }
}

/// A runtime failure.
///
/// Recoverable failure in Wyrd is a `Result` value (§9.7); these are the conditions
/// under which the *interpreter* cannot proceed — the M4 stand-in for the `abort`
/// effect, which terminates the task and surfaces to supervision (§13.6).
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum EvalError {
    #[error("`{0}` is not defined")]
    Unbound(String),
    #[error("no handler is installed for effect operation `{0}`")]
    UnhandledEffect(String),
    #[error("`{name}` expects {expected} argument(s), got {got}")]
    Arity {
        name: String,
        expected: usize,
        got: usize,
    },
    #[error("cannot apply `{op}` to {lhs} and {rhs}")]
    BadOperands {
        op: String,
        lhs: &'static str,
        rhs: &'static str,
    },
    #[error("no match arm applied")]
    NoMatchingArm,
    #[error("a continuation was resumed more than once (continuations are one-shot)")]
    ContinuationReused,
    #[error("evaluation exceeded the step limit ({0}); the program may not terminate")]
    StepLimit(u64),
    #[error("call stack deeper than {0} frames")]
    StackOverflow(usize),
    #[error("capability denied: {0}")]
    Denied(String),
    #[error("{0}")]
    Other(String),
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
    pub error: EvalError,
    pub span: Span,
    /// Lines written by `io.print` before the failure, in order.
    pub output: Vec<String>,
}

impl RuntimeError {
    #[must_use]
    pub fn new(error: EvalError, span: Span) -> Self {
        Self {
            error,
            span,
            output: Vec::new(),
        }
    }
}

pub type EvalResult = Result<Value, RuntimeError>;

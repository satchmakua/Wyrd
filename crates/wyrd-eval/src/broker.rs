//! The capability broker — authority enforced at every operation (§9.4, §15.1).
//!
//! Effects are the *static* half of the trust interlock: they say what code may
//! attempt. Capabilities are the *dynamic* half: what an execution may actually do, to
//! which targets, how much. Neither alone suffices — "a static effect row without a
//! broker states intentions it cannot enforce."
//!
//! A capability **value** is only a handle; the authority lives here, in broker state,
//! which is what makes the three governing operations possible:
//!
//! - **Attenuation** — [`Broker::narrow`], [`Broker::confine`], and
//!   [`Broker::read_only`] derive a *strictly weaker* capability: to fewer hosts, to a
//!   directory, without writing. [`Broker::narrow_methods`] and
//!   [`Broker::narrow_args`] narrow by what an operation may be given rather than
//!   where it reaches: which HTTP methods, and which values of a named argument.
//! - **Metering** — [`Broker::meter`] attaches a budget consumed at use. Spend is not
//!   an effect; it is a metered facet of the capability that authorizes the spending.
//! - **Revocation** — [`Broker::revoke`] kills a capability *and its whole subtree*,
//!   immediately. An agent's grants die with the decision to stop trusting it, not
//!   with a redeploy.
//!
//! Derivation is a tree, and every check walks from the capability to its root: an
//! operation goes ahead only if *every* capability on that chain admits it. So an
//! attenuation can never escape its parent's limits — narrowing to a host the parent
//! does not have yields a capability that reaches nothing — and a revoked ancestor
//! disables every descendant. A root's limit is the operator's grant (§9.4): the
//! program can narrow what it was given and can never widen it.
//!
//! The broker does no I/O. It is told the *real* location a path names (see
//! [`crate::host::Host::fs_resolve`]) and compares paths.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A handle into [`Broker`] state.
pub type CapId = usize;

/// A filesystem location a capability may reach: a directory and everything beneath
/// it, or a single file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// The location as written: absolute, `.` and `..` removed from the text, and no
    /// link followed. What a path is held against before the filesystem is asked
    /// anything.
    pub lexical: PathBuf,
    /// The real location: absolute, with symbolic links and `..` resolved.
    pub real: PathBuf,
    /// The path as the operator or the program wrote it, for messages.
    pub written: String,
    /// Whether it may be read.
    pub read: bool,
    /// Whether it may be written.
    pub write: bool,
}

impl Root {
    fn describe(&self) -> String {
        let mode = match (self.read, self.write) {
            (true, true) => "read, write",
            (true, false) => "read",
            (false, true) => "write",
            (false, false) => "nothing",
        };
        format!("{} ({mode})", self.written)
    }
}

/// A value an argument may be narrowed to. It is compared exactly, kind and all: the
/// text `"7"` is not the number `7`, and no other spelling of a value equals it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Exact {
    /// Text.
    Str(String),
    /// A whole number.
    Int(i64),
    /// `true` or `false`.
    Bool(bool),
}

impl std::fmt::Display for Exact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Exact::Str(text) => write!(f, "{text:?}"),
            Exact::Int(number) => write!(f, "{number}"),
            Exact::Bool(flag) => write!(f, "{flag}"),
        }
    }
}

/// What an operation was given for one of its parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Given {
    /// A value an argument can be narrowed to.
    Value(Exact),
    /// A value of another kind, named: `a List`. No narrowing admits it.
    Other(String),
    /// No argument at all.
    Nothing,
}

impl std::fmt::Display for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Given::Value(value) => write!(f, "{value}"),
            Given::Other(kind) => write!(f, "{kind}"),
            Given::Nothing => f.write_str("nothing"),
        }
    }
}

/// The values a parameter is narrowed to, as a message lists them.
fn any_of(allowed: &BTreeSet<Exact>) -> String {
    let listed: Vec<String> = allowed.iter().map(ToString::to_string).collect();
    listed.join(" or ")
}

/// One capability's own restriction on what it may reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Only these hosts, each written `host` (any port) or `host:port`.
    Hosts(BTreeSet<String>),
    /// Only these filesystem locations.
    Roots(Vec<Root>),
    /// No writing.
    ReadOnly,
    /// Only these models, each written `provider/id`.
    Models(BTreeSet<String>),
    /// Only these HTTP methods, in capitals.
    Methods(BTreeSet<String>),
    /// Only operations given these arguments: for each parameter named, one of the
    /// values listed. An operation that does not take the parameter is not admitted,
    /// because it cannot be held to it.
    Args(BTreeMap<String, BTreeSet<Exact>>),
    /// Only these labels may be taken off a value (§11.3, M32).
    Labels(BTreeSet<String>),
}

/// What an operation reaches for, which the broker checks against the capability.
#[derive(Clone, Copy, Debug)]
pub enum Access<'a> {
    /// Nothing the broker can scope: only revocation and the budget apply.
    Operation,
    /// A network host. `port` is absent where the operation names none.
    Host {
        /// The host's name.
        host: &'a str,
        /// The port, where the operation names one.
        port: Option<u16>,
    },
    /// A filesystem path as written: where it points before any link is followed.
    /// Checked first, so that a path outside every granted directory is refused
    /// without the filesystem being consulted (see [`crate::host::Host::fs_locate`]).
    Written {
        /// The path, before any link is followed.
        place: &'a Path,
        /// The path as the program wrote it, for messages.
        written: &'a str,
        /// Whether the operation writes.
        write: bool,
    },
    /// A filesystem location: where it really is, and the path as the program wrote
    /// it. A path has to be admitted both ways: as written, and as it resolves.
    Path {
        /// Where it really is.
        real: &'a Path,
        /// The path as the program wrote it, for messages.
        written: &'a str,
        /// Whether the operation writes.
        write: bool,
    },
    /// A model, as `provider/id`.
    Model {
        /// The model, as `provider/id`.
        id: &'a str,
    },
    /// The method of an HTTP request, in capitals.
    Method {
        /// The method, in capitals.
        method: &'a str,
    },
    /// What an operation of a capability a module declares was given: its parameters
    /// in the order it declares them, each with its argument.
    Args {
        /// The operation.
        operation: &'a str,
        /// Its parameters in the order it declares them, each with its argument.
        given: &'a [(&'a str, Given)],
    },
    /// A declassification: the labels it takes off a value (§11.3, M32).
    Declassify {
        /// The labels taken off, in name order.
        labels: &'a [String],
    },
}

/// Why the broker refused an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denial {
    /// The capability, or one it was derived from, has been revoked.
    Revoked {
        /// The capability's name.
        name: String,
    },
    /// The host is outside what the capability may reach. `granted` says whether the
    /// limit that refused it is the operator's grant, rather than the program's own
    /// narrowing.
    HostNotAllowed {
        /// The capability's name.
        name: String,
        /// The host asked for.
        host: String,
        /// The hosts it may reach.
        allowed: Vec<String>,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// The path is outside what the capability may reach, or may not be reached that
    /// way.
    PathNotAllowed {
        /// The capability's name.
        name: String,
        /// The path as the program wrote it.
        path: String,
        /// Where that path really is.
        real: String,
        /// Whether it was a write.
        write: bool,
        /// The places it may reach, and how.
        allowed: Vec<String>,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// The capability was made read-only.
    ReadOnly {
        /// The capability's name.
        name: String,
        /// The path it tried to write.
        path: String,
    },
    /// The capability's budget is exhausted. `granted` says whether the budget is one
    /// the operator set; `at` is the capability on the chain whose budget it is.
    BudgetExhausted {
        /// The capability's name.
        name: String,
        /// Whether the budget is the operator's.
        granted: bool,
        /// The capability on the chain whose budget it is.
        at: CapId,
    },
    /// The capability does not declare this operation.
    UnknownOperation {
        /// The capability's name.
        name: String,
        /// The operation asked for.
        operation: String,
    },
    /// The model is outside what the capability may call. `granted` says whether the
    /// limit that refused it is the operator's grant.
    ModelNotAllowed {
        /// The capability's name.
        name: String,
        /// The model asked for.
        model: String,
        /// The models it may call.
        allowed: Vec<String>,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// A budget of tokens or of money does not cover the most this call could take.
    /// `needs` and `left` are tokens, or nanodollars. `granted` says whether the budget
    /// is one the operator set; `at` is the capability on the chain whose budget it is.
    OverBudget {
        /// The capability's name.
        name: String,
        /// Whether the budget is of money, rather than tokens.
        money: bool,
        /// The most the call could take.
        needs: u64,
        /// What the budget has left.
        left: u64,
        /// Whether the budget is the operator's.
        granted: bool,
        /// The capability on the chain whose budget it is.
        at: CapId,
    },
    /// The capability has a budget of money, and the operator gave no price for the
    /// model, so what a call could cost cannot be known.
    Unpriced {
        /// The capability's name.
        name: String,
        /// The model with no price.
        model: String,
    },
    /// The capability may call several models, and a call goes to one: the broker
    /// does not choose for the program.
    SeveralModels {
        /// The capability's name.
        name: String,
        /// The models it may call.
        models: Vec<String>,
    },
    /// The request's method is outside what the capability may use.
    MethodNotAllowed {
        /// The capability's name.
        name: String,
        /// The method asked for.
        method: String,
        /// The methods it may use.
        allowed: Vec<String>,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// An argument is not one the capability was narrowed to.
    ArgNotAllowed {
        /// The capability's name.
        name: String,
        /// The operation.
        operation: String,
        /// The parameter it was narrowed by.
        parameter: String,
        /// Boxed, so that a denial stays small enough to pass around.
        given: Box<Given>,
        /// The values it was narrowed to, as a message lists them.
        allowed: String,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// The capability is narrowed by a parameter this operation does not take, so the
    /// operation cannot be held to it.
    ArgNotTaken {
        /// The capability's name.
        name: String,
        /// The operation.
        operation: String,
        /// The parameter it is narrowed by.
        parameter: String,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
    /// On a capability narrowed by argument, an argument was named for one parameter
    /// and put in another's place. What the broker judges by name has to be what the
    /// operation receives by position.
    ArgOutOfPlace {
        /// The capability's name.
        name: String,
        /// The operation.
        operation: String,
        /// The argument's name.
        argument: String,
        /// Where it was put: "in the place of `repo`".
        place: String,
    },
    /// A declassification would take off a label the capability does not cover, or
    /// the capability covers none at all (M32).
    LabelsNotAllowed {
        /// The capability's name.
        name: String,
        /// The labels it does not cover, of those to be taken off.
        labels: Vec<String>,
        /// The labels it may take off.
        allowed: Vec<String>,
        /// Whether the limit is the operator's grant.
        granted: bool,
    },
}

/// The limit that refused an operation, as data: which capability, what kind of limit,
/// who set it, what it allows, and what was asked of it. A report carries this beside
/// the sentence, so that a tool reading a refusal does not have to parse one (§16.5).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Refused {
    /// The capability's name.
    pub capability: String,
    /// `host`, `path`, `read-only`, `model`, `method`, `argument`, `label`, `budget`,
    /// `revoked`, or `operation`.
    pub limit: &'static str,
    /// Who set it: `operator`, for a grant, or `program`, for a narrowing or a budget
    /// of its own.
    pub set_by: &'static str,
    /// What the limit allows, as it was written.
    pub allows: Vec<String>,
    /// What was asked for.
    pub asked: String,
}

impl Denial {
    /// The limit that refused, as data.
    #[must_use]
    pub fn refused(&self) -> Refused {
        let (limit, granted) = self.limit();
        let (allows, asked) = self.asked();
        Refused {
            capability: self.capability().to_string(),
            limit,
            set_by: if granted { "operator" } else { "program" },
            allows,
            asked,
        }
    }

    /// The capability that refused.
    fn capability(&self) -> &str {
        match self {
            Denial::Revoked { name }
            | Denial::HostNotAllowed { name, .. }
            | Denial::PathNotAllowed { name, .. }
            | Denial::ReadOnly { name, .. }
            | Denial::BudgetExhausted { name, .. }
            | Denial::UnknownOperation { name, .. }
            | Denial::ModelNotAllowed { name, .. }
            | Denial::OverBudget { name, .. }
            | Denial::Unpriced { name, .. }
            | Denial::SeveralModels { name, .. }
            | Denial::MethodNotAllowed { name, .. }
            | Denial::ArgNotAllowed { name, .. }
            | Denial::ArgNotTaken { name, .. }
            | Denial::ArgOutOfPlace { name, .. }
            | Denial::LabelsNotAllowed { name, .. } => name,
        }
    }

    /// What kind of limit refused, and whether the operator set it.
    fn limit(&self) -> (&'static str, bool) {
        match self {
            Denial::Revoked { .. } => ("revoked", false),
            Denial::HostNotAllowed { granted, .. } => ("host", *granted),
            Denial::PathNotAllowed { granted, .. } => ("path", *granted),
            Denial::ReadOnly { .. } => ("read-only", false),
            Denial::BudgetExhausted { granted, .. } | Denial::OverBudget { granted, .. } => {
                ("budget", *granted)
            }
            Denial::Unpriced { .. } => ("budget", false),
            Denial::UnknownOperation { .. } => ("operation", false),
            Denial::ModelNotAllowed { granted, .. } => ("model", *granted),
            Denial::SeveralModels { .. } => ("model", false),
            Denial::MethodNotAllowed { granted, .. } => ("method", *granted),
            Denial::ArgNotAllowed { granted, .. } | Denial::ArgNotTaken { granted, .. } => {
                ("argument", *granted)
            }
            Denial::ArgOutOfPlace { .. } => ("argument", false),
            Denial::LabelsNotAllowed { granted, .. } => ("label", *granted),
        }
    }

    /// What the limit allows, as it was written, and what was asked of it.
    fn asked(&self) -> (Vec<String>, String) {
        match self {
            Denial::Revoked { .. } => (Vec::new(), String::new()),
            Denial::HostNotAllowed { host, allowed, .. } => (allowed.clone(), host.clone()),
            Denial::PathNotAllowed { path, allowed, .. } => (allowed.clone(), path.clone()),
            Denial::ReadOnly { path, .. } => (Vec::new(), path.clone()),
            Denial::BudgetExhausted { .. } => (Vec::new(), "one use".to_string()),
            Denial::UnknownOperation { operation, .. } => (Vec::new(), operation.clone()),
            Denial::ModelNotAllowed { model, allowed, .. } => (allowed.clone(), model.clone()),
            Denial::SeveralModels { models, .. } => (models.clone(), String::new()),
            Denial::OverBudget {
                money, needs, left, ..
            } => {
                let amount = |n: u64| {
                    if *money {
                        crate::host::dollars(n)
                    } else {
                        format!("{n} tokens")
                    }
                };
                // What is left is rounded down and what was asked up, as in the message.
                let asked = if *money {
                    needs.saturating_add(999)
                } else {
                    *needs
                };
                (vec![amount(*left)], amount(asked))
            }
            Denial::Unpriced { model, .. } => (Vec::new(), model.clone()),
            Denial::MethodNotAllowed {
                method, allowed, ..
            } => (allowed.clone(), method.clone()),
            Denial::ArgNotAllowed {
                operation,
                parameter,
                given,
                allowed,
                ..
            } => (
                vec![format!("{parameter}: {allowed}")],
                format!("{operation}({parameter}: {given})"),
            ),
            Denial::ArgNotTaken {
                operation,
                parameter,
                ..
            } => (vec![parameter.clone()], operation.clone()),
            Denial::ArgOutOfPlace {
                operation,
                argument,
                place,
                ..
            } => (Vec::new(), format!("{operation}({argument}: … {place})")),
            Denial::LabelsNotAllowed {
                labels, allowed, ..
            } => (allowed.clone(), labels.join(", ")),
        }
    }

    /// The grant that would permit what was refused, when it was the operator's grant
    /// that refused it. Granting it is the operator's decision; this names the flag.
    #[must_use]
    pub fn grant_flag(&self) -> Option<String> {
        match self {
            Denial::HostNotAllowed {
                host,
                granted: true,
                ..
            } => Some(format!("--grant net={host}")),
            Denial::PathNotAllowed {
                path,
                write,
                granted: true,
                ..
            } => {
                let kind = if *write { "fs.write" } else { "fs.read" };
                Some(format!("--grant {kind}={path}"))
            }
            Denial::ModelNotAllowed {
                model,
                granted: true,
                ..
            } if model.is_empty() => Some("--grant model=<provider>/<id>".to_string()),
            Denial::ModelNotAllowed {
                model,
                granted: true,
                ..
            } => Some(format!("--grant model={model}")),
            Denial::Unpriced { model, .. } => Some(format!(
                "--grant model.price={model}=<dollars per million input tokens>:<per million output tokens>"
            )),
            Denial::MethodNotAllowed {
                method,
                allowed,
                granted: true,
                ..
            } => {
                let mut methods = allowed.clone();
                methods.push(method.clone());
                Some(format!("--grant net.methods={}", methods.join(",")))
            }
            Denial::ArgNotAllowed {
                name,
                parameter,
                given,
                granted: true,
                ..
            } => match given.as_ref() {
                Given::Value(Exact::Str(text)) => Some(format!(
                    "--grant {name}.{parameter}={}",
                    crate::grants::flag_value(text)
                )),
                Given::Value(other) => Some(format!("--grant {name}.{parameter}={other}")),
                Given::Other(_) | Given::Nothing => None,
            },
            // A budget the operator set is the operator's to raise.
            Denial::BudgetExhausted {
                name,
                granted: true,
                ..
            } => Some(match name.as_str() {
                "Net" => "--grant net.requests=<a larger budget>".to_string(),
                "Model" => "--grant model.calls=<a larger budget>".to_string(),
                // A capability the module declares, metered by `<Capability>.uses`.
                declared => format!("--grant {declared}.uses=<a larger budget>"),
            }),
            Denial::OverBudget {
                name,
                money,
                granted: true,
                ..
            } => {
                let scope = if *money { "usd" } else { "tokens" };
                Some(format!(
                    "--grant {}.{scope}=<a larger budget>",
                    name.to_lowercase()
                ))
            }
            // One label to a flag. A capability granted nothing names no label to ask
            // for: which label a run may take off is the operator's to say.
            Denial::LabelsNotAllowed {
                labels,
                granted: true,
                ..
            } if labels.is_empty() => Some("--grant declassify=<label>".to_string()),
            Denial::LabelsNotAllowed {
                labels,
                granted: true,
                ..
            } => {
                let flags: Vec<String> = labels
                    .iter()
                    .map(|label| format!("--grant declassify={label}"))
                    .collect();
                Some(flags.join(" "))
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for Denial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Denial::Revoked { name } => {
                write!(f, "capability `{name}` has been revoked")
            }
            Denial::HostNotAllowed {
                name,
                allowed,
                granted: true,
                ..
            } if allowed.is_empty() => write!(f, "this run was not granted `{name}`"),
            Denial::HostNotAllowed {
                name,
                host,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                write!(
                    f,
                    "{whose} `{name}` does not authorize host `{host}` ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::PathNotAllowed {
                name,
                allowed,
                granted: true,
                ..
            } if allowed.is_empty() => write!(f, "this run was not granted `{name}`"),
            Denial::PathNotAllowed {
                name,
                path,
                real,
                write,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                let verb = if *write { "writing" } else { "reading" };
                write!(
                    f,
                    "{whose} `{name}` does not authorize {verb} `{path}`, which is {real} \
                     ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::ReadOnly { name, path } => write!(
                f,
                "capability `{name}` is read-only and does not authorize writing `{path}`"
            ),
            Denial::BudgetExhausted {
                name,
                granted: true,
                ..
            } => write!(f, "this run's budget for `{name}` is exhausted"),
            Denial::BudgetExhausted { name, .. } => {
                write!(f, "capability `{name}` has exhausted its budget")
            }
            Denial::MethodNotAllowed { .. }
            | Denial::ArgNotAllowed { .. }
            | Denial::ArgOutOfPlace { .. }
            | Denial::ArgNotTaken { .. } => f.write_str(&self.of_what_was_given()),
            Denial::UnknownOperation { name, operation } => {
                write!(f, "capability `{name}` has no operation `{operation}`")
            }
            Denial::ModelNotAllowed { .. }
            | Denial::OverBudget { .. }
            | Denial::Unpriced { .. }
            | Denial::SeveralModels { .. } => f.write_str(&self.of_a_model()),
            Denial::LabelsNotAllowed { .. } => f.write_str(&self.of_labels()),
        }
    }
}

impl Denial {
    /// A refusal of what an operation was given — its method, or an argument — in
    /// words; nothing, for a refusal of anything else.
    fn of_what_was_given(&self) -> String {
        match self {
            Denial::MethodNotAllowed {
                name,
                method,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                format!(
                    "{whose} `{name}` does not authorize `{method}` requests ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::ArgNotAllowed {
                name,
                operation,
                parameter,
                given,
                allowed,
                granted,
            } => {
                let whose = if *granted {
                    format!("this run's grant of `{name}` is for")
                } else {
                    format!("capability `{name}` is narrowed to")
                };
                format!(
                    "{whose} `{parameter}: {allowed}`, and `{operation}` was given \
                     `{parameter}: {given}`"
                )
            }
            Denial::ArgOutOfPlace {
                name,
                operation,
                argument,
                place,
            } => format!(
                "capability `{name}` is narrowed by argument, and `{operation}` was given \
                 `{argument}:` {place}: each argument has to be where its parameter is, so \
                 that what is judged is what the operation receives"
            ),
            Denial::ArgNotTaken {
                name,
                operation,
                parameter,
                granted,
            } => {
                let whose = if *granted {
                    format!("this run's grant of `{name}` is narrowed by")
                } else {
                    format!("capability `{name}` is narrowed by")
                };
                format!(
                    "{whose} `{parameter}`, and `{operation}` takes no `{parameter}`, so it \
                     cannot be held to that"
                )
            }
            _ => String::new(),
        }
    }

    /// A refusal of a declassification, in words; nothing, for a refusal of anything
    /// else.
    fn of_labels(&self) -> String {
        let Denial::LabelsNotAllowed {
            name,
            labels,
            allowed,
            granted,
        } = self
        else {
            return String::new();
        };
        if allowed.is_empty() {
            return if *granted {
                format!("this run was not granted `{name}`")
            } else {
                format!("capability `{name}` was narrowed to no label")
            };
        }
        let (whose, list) = if *granted {
            ("this run's grant of", "granted")
        } else {
            ("capability", "allowed")
        };
        let taken: Vec<String> = labels.iter().map(|label| format!("`{label}`")).collect();
        format!(
            "{whose} `{name}` does not authorize taking {} off a value ({list}: {})",
            taken.join(", "),
            allowed.join(", ")
        )
    }

    /// A refusal of a model call, in words; nothing, for a refusal of anything else.
    fn of_a_model(&self) -> String {
        match self {
            Denial::ModelNotAllowed {
                name,
                allowed,
                granted: true,
                ..
            } if allowed.is_empty() => format!("this run was not granted `{name}`"),
            Denial::ModelNotAllowed { name, allowed, .. } if allowed.is_empty() => {
                format!("capability `{name}` was narrowed to no model")
            }
            Denial::ModelNotAllowed {
                name,
                model,
                allowed,
                granted,
            } => {
                let (whose, list) = if *granted {
                    ("this run's grant of", "granted")
                } else {
                    ("capability", "allowed")
                };
                format!(
                    "{whose} `{name}` does not authorize the model `{model}` ({list}: {})",
                    allowed.join(", ")
                )
            }
            Denial::OverBudget {
                name,
                money: false,
                needs,
                left,
                granted,
                ..
            } => format!(
                "{} has {left} tokens left of its budget, and this call could take {needs}: \
                 its prompt at a token a byte, and the most its answer may be",
                whose_budget(name, *granted)
            ),
            // What is left is rounded down and what the call could cost up, so the two
            // never read the same.
            Denial::OverBudget {
                name,
                needs,
                left,
                granted,
                ..
            } => format!(
                "{} has {} left of its budget, and this call could cost {}: its prompt at a \
                 token a byte, and the most its answer may be",
                whose_budget(name, *granted),
                crate::host::dollars(*left),
                crate::host::dollars(needs.saturating_add(999))
            ),
            Denial::Unpriced { name, model } => format!(
                "capability `{name}` has a budget in dollars, and no price was given for \
                 `{model}`, so what a call could cost is not known"
            ),
            Denial::SeveralModels { name, models } => format!(
                "capability `{name}` may call {} models ({}), and a call goes to one: narrow \
                 it to that one first, as `model.narrow(models: [\"{}\"])`",
                models.len(),
                models.join(", "),
                models.first().map_or("", String::as_str)
            ),
            _ => String::new(),
        }
    }
}

/// A host that a limit on hosts does not admit, as a refusal names it: the narrowest
/// grant that would admit it — with its port when that is not a web default, or when
/// the limit is already port-specific for that host. Nothing, if the limit admits it.
fn host_outside(allowed: &BTreeSet<String>, host: &str, port: Option<u16>) -> Option<String> {
    let with_port = port.map(|p| format!("{host}:{p}"));
    if allowed.contains(host) || with_port.as_ref().is_some_and(|hp| allowed.contains(hp)) {
        return None;
    }
    let specific = allowed.iter().any(|a| {
        a.rsplit_once(':')
            .is_some_and(|(h, p)| h == host && p.chars().all(|c| c.is_ascii_digit()))
    });
    let unusual = port.is_some_and(|p| !matches!(p, 80 | 443));
    Some(match with_port {
        Some(with_port) if specific || unusual => with_port,
        _ => host.to_string(),
    })
}

/// The labels a declassification would take off that a limit does not cover, as a
/// denial: nothing, if it covers them all. A limit that covers no label refuses even a
/// declassification that takes none off: the capability was not granted, and says so.
fn labels_denial(
    allowed: &BTreeSet<String>,
    labels: &[String],
    name: &str,
    granted: bool,
) -> Option<Denial> {
    let outside: Vec<String> = labels
        .iter()
        .filter(|label| !allowed.contains(*label))
        .cloned()
        .collect();
    (!outside.is_empty() || allowed.is_empty()).then(|| Denial::LabelsNotAllowed {
        name: name.to_string(),
        labels: outside,
        allowed: allowed.iter().cloned().collect(),
        granted,
    })
}

/// The first parameter a limit names that an operation was not given an allowed value
/// for, as a denial: a value outside the limit, or no such parameter at all.
fn args_denial(
    limits: &BTreeMap<String, BTreeSet<Exact>>,
    operation: &str,
    given: &[(&str, Given)],
    name: &str,
    granted: bool,
) -> Option<Denial> {
    for (parameter, allowed) in limits {
        match given.iter().find(|(passed, _)| passed == parameter) {
            None => {
                return Some(Denial::ArgNotTaken {
                    name: name.to_string(),
                    operation: operation.to_string(),
                    parameter: parameter.clone(),
                    granted,
                })
            }
            Some((_, Given::Value(value))) if allowed.contains(value) => {}
            Some((_, given)) => {
                return Some(Denial::ArgNotAllowed {
                    name: name.to_string(),
                    operation: operation.to_string(),
                    parameter: parameter.clone(),
                    given: Box::new(given.clone()),
                    allowed: any_of(allowed),
                    granted,
                })
            }
        }
    }
    None
}

/// Whose budget a refusal is about: the program's own, or one the operator set.
fn whose_budget(name: &str, granted: bool) -> String {
    if granted {
        format!("this run's grant of `{name}`")
    } else {
        format!("capability `{name}`")
    }
}

/// The authority a single capability carries.
#[derive(Clone, Debug)]
struct CapState {
    name: String,
    /// This capability's own restriction; `None` restricts nothing further.
    limit: Option<Limit>,
    /// Whether `limit` is the operator's grant rather than the program's narrowing.
    granted: bool,
    /// Remaining uses; `None` means unmetered.
    remaining: Option<u64>,
    /// The budget it was metered with, for describing how it came to be.
    budget: Option<u64>,
    /// Remaining tokens; `None` means no budget of tokens.
    tokens: Option<u64>,
    /// Remaining money, in nanodollars; `None` means no budget of money.
    money: Option<u64>,
    /// The budgets of tokens and money it was metered with.
    spend: (Option<u64>, Option<u64>),
    revoked: bool,
    /// The capability this was derived from, if any — the derivation chain.
    parent: Option<CapId>,
}

impl CapState {
    /// What this step of a derivation did, in words.
    fn describe(&self) -> String {
        let name = &self.name;
        let places = |roots: &[Root]| -> String {
            let described: Vec<String> = roots.iter().map(Root::describe).collect();
            described.join(", ")
        };
        let hosts = |hosts: &BTreeSet<String>| -> String {
            hosts.iter().cloned().collect::<Vec<_>>().join(", ")
        };
        match (self.parent, &self.limit) {
            (None, _) if !self.granted => format!("`{name}` minted for the entry point"),
            (None, None) => format!("`{name}` granted in full"),
            (
                None,
                Some(Limit::Hosts(allowed) | Limit::Models(allowed) | Limit::Labels(allowed)),
            ) if allowed.is_empty() => {
                format!("`{name}` not granted")
            }
            (None, Some(Limit::Roots(roots))) if roots.is_empty() => {
                format!("`{name}` not granted")
            }
            (
                None,
                Some(Limit::Hosts(allowed) | Limit::Models(allowed) | Limit::Labels(allowed)),
            ) => {
                format!("`{name}` granted for {}", hosts(allowed))
            }
            (None, Some(Limit::Roots(roots))) => format!("`{name}` granted for {}", places(roots)),
            (_, Some(Limit::Hosts(allowed) | Limit::Models(allowed) | Limit::Labels(allowed))) => {
                format!("narrowed to {}", hosts(allowed))
            }
            (_, Some(Limit::Roots(roots))) => format!("confined to {}", places(roots)),
            (_, Some(Limit::ReadOnly)) => "made read-only".to_string(),
            (_, Some(Limit::Methods(allowed))) => {
                format!("{} {}", self.narrowing(), hosts(allowed))
            }
            (_, Some(Limit::Args(limits))) => {
                let each: Vec<String> = limits
                    .iter()
                    .map(|(parameter, allowed)| format!("{parameter}: {}", any_of(allowed)))
                    .collect();
                format!("{} {}", self.narrowing(), each.join(", "))
            }
            (_, None) => {
                let mut budgets = Vec::new();
                if let Some(uses) = self.budget {
                    budgets.push(format!("{uses} uses"));
                }
                if let Some(tokens) = self.spend.0 {
                    budgets.push(format!("{tokens} tokens"));
                }
                if let Some(money) = self.spend.1 {
                    budgets.push(crate::host::dollars(money));
                }
                if budgets.is_empty() {
                    "derived".to_string()
                } else if self.granted {
                    format!("limited by the operator to {}", budgets.join(", "))
                } else {
                    format!("metered to {}", budgets.join(", "))
                }
            }
        }
    }

    /// How a narrowing reads, by whose it is: the program's, or one the operator made
    /// before the program had the capability.
    fn narrowing(&self) -> &'static str {
        if self.granted {
            "limited by the operator to"
        } else {
            "narrowed to"
        }
    }
}

/// The broker: it issues, attenuates, meters, and revokes, and it is consulted at
/// every operation that crosses to the world.
#[derive(Clone, Debug, Default)]
pub struct Broker {
    caps: Vec<CapState>,
}

/// Whether `place` is `root` or beneath it, compared a component at a time.
///
/// A path's syntax is its host's. Built for Windows, this is the platform's own
/// comparison. Built for anything else, a path written the Windows way is read by
/// Windows rules ([`crate::winpath`]), so a WebAssembly component run by a host on
/// Windows confines a program as a build for Windows does (M23). Every path compared
/// here is one a host answered, and a host that is not Windows never answers one
/// written that way.
pub(crate) fn beneath(place: &Path, root: &Path) -> bool {
    #[cfg(not(windows))]
    if let (Some(place), Some(root)) = (place.to_str(), root.to_str()) {
        if crate::winpath::written(place) || crate::winpath::written(root) {
            return crate::winpath::beneath(place, root);
        }
    }
    place.starts_with(root)
}

/// A real path in the form people write, without the `\\?\` prefix Windows gives a
/// resolved one.
fn display_path(real: &Path) -> String {
    let text = real.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

impl Broker {
    /// A broker that has issued no capability yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn issue(&mut self, name: &str, limit: Option<Limit>, granted: bool) -> CapId {
        self.caps.push(CapState {
            name: name.to_string(),
            limit,
            granted,
            remaining: None,
            budget: None,
            tokens: None,
            money: None,
            spend: (None, None),
            revoked: false,
            parent: None,
        });
        self.caps.len() - 1
    }

    fn derive(&mut self, id: CapId, limit: Option<Limit>, remaining: Option<u64>) -> CapId {
        let name = self.name_of(id).to_string();
        self.caps.push(CapState {
            name,
            limit,
            granted: false,
            remaining,
            budget: remaining,
            tokens: None,
            money: None,
            spend: (None, None),
            revoked: false,
            parent: Some(id),
        });
        self.caps.len() - 1
    }

    /// How a capability came to be, from the operator's grant down: one entry per step
    /// of its derivation, `#id` and what that step did. A journal records this as the
    /// authority behind each interaction (§13.4).
    #[must_use]
    pub fn lineage(&self, id: CapId) -> Vec<String> {
        let mut steps: Vec<String> = self
            .chain(id)
            .map(|(id, cap)| format!("#{id} {}", cap.describe()))
            .collect();
        steps.reverse();
        steps
    }

    /// Mint an unrestricted root. Only the runtime does this — there is no way for
    /// program text to forge one, which is what makes authority unforgeable.
    pub fn root(&mut self, name: &str) -> CapId {
        self.issue(name, None, false)
    }

    /// Mint a root limited to what the operator granted (`None`: everything of its
    /// kind). A program holding it can narrow it and can never widen it.
    pub fn grant(&mut self, name: &str, limit: Option<Limit>) -> CapId {
        self.issue(name, limit, true)
    }

    /// The capability's declared name.
    #[must_use]
    pub fn name_of(&self, id: CapId) -> &str {
        self.caps.get(id).map_or("?", |c| c.name.as_str())
    }

    /// Derive a capability restricted to `hosts`, each `host` or `host:port`.
    ///
    /// Strictly weakening: the parent's limits still apply, so naming a host the
    /// parent cannot reach gains nothing.
    pub fn narrow(&mut self, id: CapId, hosts: &[String]) -> CapId {
        let hosts = hosts.iter().map(|h| h.to_ascii_lowercase()).collect();
        self.derive(id, Some(Limit::Hosts(hosts)), None)
    }

    /// Derive a capability restricted to one filesystem location and what is beneath
    /// it. The parent's limits still apply.
    pub fn confine(&mut self, id: CapId, root: Root) -> CapId {
        self.derive(id, Some(Limit::Roots(vec![root])), None)
    }

    /// Derive a capability that cannot write.
    pub fn read_only(&mut self, id: CapId) -> CapId {
        self.derive(id, Some(Limit::ReadOnly), None)
    }

    /// Derive a capability with a use budget. The parent's budget still applies:
    /// every metered capability on the chain is charged for every use.
    pub fn meter(&mut self, id: CapId, requests: u64) -> CapId {
        self.derive(id, None, Some(requests))
    }

    /// Derive a capability restricted to these HTTP methods. The parent's limits still
    /// apply, so naming a method the parent cannot use gains nothing.
    pub fn narrow_methods(&mut self, id: CapId, methods: &[String]) -> CapId {
        let methods = methods.iter().map(|m| m.to_ascii_uppercase()).collect();
        self.derive(id, Some(Limit::Methods(methods)), None)
    }

    /// Derive a capability restricted by what its operations may be given: for each
    /// parameter named, only the values listed. The parent's limits still apply.
    pub fn narrow_args(&mut self, id: CapId, args: BTreeMap<String, BTreeSet<Exact>>) -> CapId {
        self.derive(id, Some(Limit::Args(args)), None)
    }

    /// Say that a derived capability's limit or budget is the operator's: one the run
    /// was started with, set before the program held anything. A refusal by it then
    /// names the flag, as a refusal by any grant does.
    pub fn by_operator(&mut self, id: CapId) {
        if let Some(cap) = self.caps.get_mut(id) {
            cap.granted = true;
        }
    }

    /// Whether any limit on the capability's chain is over arguments.
    #[must_use]
    pub fn narrowed_by_argument(&self, id: CapId) -> bool {
        self.chain(id)
            .any(|(_, cap)| matches!(cap.limit, Some(Limit::Args(_))))
    }

    /// Derive a capability restricted to `models`, each `provider/id`. The parent's
    /// limits still apply, so naming a model the parent cannot call gains nothing.
    pub fn narrow_models(&mut self, id: CapId, models: &[String]) -> CapId {
        let models = models.iter().cloned().collect();
        self.derive(id, Some(Limit::Models(models)), None)
    }

    /// Derive a capability with budgets of uses, of tokens, and of money in
    /// nanodollars: whichever are given. The parent's budgets still apply: every
    /// budget on the chain has to cover a call, and every one is charged for it.
    pub fn meter_spend(
        &mut self,
        id: CapId,
        uses: Option<u64>,
        tokens: Option<u64>,
        nanodollars: Option<u64>,
    ) -> CapId {
        let derived = self.derive(id, None, uses);
        let cap = &mut self.caps[derived];
        cap.tokens = tokens;
        cap.money = nanodollars;
        cap.spend = (tokens, nanodollars);
        derived
    }

    /// Derive a capability that may take off only `labels` (M32). The parent's limits
    /// still apply, so naming a label the parent does not cover gains nothing.
    pub fn narrow_labels(&mut self, id: CapId, labels: &[String]) -> CapId {
        let labels = labels.iter().cloned().collect();
        self.derive(id, Some(Limit::Labels(labels)), None)
    }

    /// The models a capability may call: the ones every limit on its chain names.
    #[must_use]
    pub fn models(&self, id: CapId) -> Vec<String> {
        let mut limits = self.chain(id).filter_map(|(_, cap)| match &cap.limit {
            Some(Limit::Models(models)) => Some(models),
            _ => None,
        });
        let Some(nearest) = limits.next() else {
            return Vec::new();
        };
        let above: Vec<&BTreeSet<String>> = limits.collect();
        nearest
            .iter()
            .filter(|model| above.iter().all(|limit| limit.contains(*model)))
            .cloned()
            .collect()
    }

    /// The one model a call on this capability goes to. A program says which by
    /// narrowing, and the operator by granting one; the broker never chooses.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] saying why there is no one model: the capability is
    /// revoked, a limit on its chain refuses what it was narrowed to, or it may call
    /// several.
    pub fn model_for(&self, id: CapId) -> Result<String, Denial> {
        let mut models = self.models(id);
        if models.len() > 1 {
            return Err(Denial::SeveralModels {
                name: self.name_of(id).to_string(),
                models,
            });
        }
        if let Some(model) = models.pop() {
            self.check(id, Access::Model { id: &model })?;
            return Ok(model);
        }
        // None: say which limit refuses what the nearest one names.
        let named = self
            .chain(id)
            .find_map(|(_, cap)| match &cap.limit {
                Some(Limit::Models(models)) => models.iter().next().cloned(),
                _ => None,
            })
            .unwrap_or_default();
        self.check(id, Access::Model { id: &named })?;
        Err(Denial::ModelNotAllowed {
            name: self.name_of(id).to_string(),
            model: named,
            allowed: Vec::new(),
            granted: false,
        })
    }

    /// Whether every budget of tokens and of money on the chain covers the most a
    /// call to `model` could take — `tokens`, and `cost` in nanodollars if the model
    /// has a price — without spending anything.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] naming the budget that does not cover it, or the budget
    /// of money that cannot be held to a model with no price.
    pub fn admit(
        &self,
        id: CapId,
        model: &str,
        tokens: u64,
        cost: Option<u64>,
    ) -> Result<(), Denial> {
        for (at, cap) in self.chain(id) {
            if let Some(left) = cap.tokens {
                if tokens > left {
                    return Err(Denial::OverBudget {
                        name: cap.name.clone(),
                        money: false,
                        needs: tokens,
                        left,
                        granted: cap.granted,
                        at,
                    });
                }
            }
            if let Some(left) = cap.money {
                let Some(cost) = cost else {
                    return Err(Denial::Unpriced {
                        name: cap.name.clone(),
                        model: model.to_string(),
                    });
                };
                if cost > left {
                    return Err(Denial::OverBudget {
                        name: cap.name.clone(),
                        money: true,
                        needs: cost,
                        left,
                        granted: cap.granted,
                        at,
                    });
                }
            }
        }
        Ok(())
    }

    /// Charge what a call used — `tokens`, and `cost` in nanodollars if it has one —
    /// to every budget of tokens and of money on the chain.
    pub fn charge(&mut self, id: CapId, tokens: u64, cost: Option<u64>) {
        let chain: Vec<CapId> = self.chain(id).map(|(id, _)| id).collect();
        for id in chain {
            let cap = &mut self.caps[id];
            cap.tokens = cap.tokens.map(|left| left.saturating_sub(tokens));
            if let Some(cost) = cost {
                cap.money = cap.money.map(|left| left.saturating_sub(cost));
            }
        }
    }

    /// What is left of a capability's own budgets of tokens and of money, for
    /// reporting.
    #[must_use]
    pub fn spend_left(&self, id: CapId) -> (Option<u64>, Option<u64>) {
        self.caps
            .get(id)
            .map_or((None, None), |cap| (cap.tokens, cap.money))
    }

    /// Revoke a capability. Every capability derived from it is dead too, because
    /// authorization walks the chain.
    pub fn revoke(&mut self, id: CapId) {
        if let Some(cap) = self.caps.get_mut(id) {
            cap.revoked = true;
        }
    }

    /// The capability and its ancestors, nearest first. The chain is finite: a
    /// capability's parent always has a smaller id.
    fn chain(&self, id: CapId) -> impl Iterator<Item = (CapId, &CapState)> {
        let mut cursor = Some(id);
        std::iter::from_fn(move || {
            let current = cursor?;
            let cap = self.caps.get(current)?;
            cursor = cap.parent;
            Some((current, cap))
        })
    }

    /// Whether this capability or any ancestor is revoked. An unknown id counts as
    /// revoked: it authorizes nothing.
    #[must_use]
    pub fn is_revoked(&self, id: CapId) -> bool {
        id >= self.caps.len() || self.chain(id).any(|(_, cap)| cap.revoked)
    }

    /// The first limit on the chain that does not admit `access`, as a denial.
    fn scope_denial(&self, id: CapId, access: Access) -> Option<Denial> {
        for (_, cap) in self.chain(id) {
            let Some(limit) = &cap.limit else { continue };
            let name = cap.name.clone();
            match (limit, access) {
                (Limit::Hosts(allowed), Access::Host { host, port }) => {
                    if let Some(shown) = host_outside(allowed, host, port) {
                        return Some(Denial::HostNotAllowed {
                            name,
                            host: shown,
                            allowed: allowed.iter().cloned().collect(),
                            granted: cap.granted,
                        });
                    }
                }
                (Limit::Roots(roots), Access::Written { .. } | Access::Path { .. }) => {
                    let (place, written, write, lexical) = match access {
                        Access::Written {
                            place,
                            written,
                            write,
                        } => (place, written, write, true),
                        Access::Path {
                            real,
                            written,
                            write,
                        } => (real, written, write, false),
                        _ => continue,
                    };
                    let admitted = roots.iter().any(|root| {
                        let within = if lexical { &root.lexical } else { &root.real };
                        beneath(place, within) && if write { root.write } else { root.read }
                    });
                    if !admitted {
                        return Some(Denial::PathNotAllowed {
                            name,
                            path: written.to_string(),
                            real: display_path(place),
                            write,
                            allowed: roots.iter().map(Root::describe).collect(),
                            granted: cap.granted,
                        });
                    }
                }
                (
                    Limit::ReadOnly,
                    Access::Written {
                        written,
                        write: true,
                        ..
                    }
                    | Access::Path {
                        written,
                        write: true,
                        ..
                    },
                ) => {
                    return Some(Denial::ReadOnly {
                        name,
                        path: written.to_string(),
                    });
                }
                (Limit::Methods(allowed), Access::Method { method })
                    if !allowed.contains(method) =>
                {
                    return Some(Denial::MethodNotAllowed {
                        name,
                        method: method.to_string(),
                        allowed: allowed.iter().cloned().collect(),
                        granted: cap.granted,
                    });
                }
                (Limit::Args(limits), Access::Args { operation, given }) => {
                    let refused = args_denial(limits, operation, given, &name, cap.granted);
                    if refused.is_some() {
                        return refused;
                    }
                }
                (Limit::Models(allowed), Access::Model { id }) if !allowed.contains(id) => {
                    return Some(Denial::ModelNotAllowed {
                        name,
                        model: id.to_string(),
                        allowed: allowed.iter().cloned().collect(),
                        granted: cap.granted,
                    });
                }
                (Limit::Labels(allowed), Access::Declassify { labels }) => {
                    let refused = labels_denial(allowed, labels, &name, cap.granted);
                    if refused.is_some() {
                        return refused;
                    }
                }
                // A limit of one kind says nothing about an access of another.
                _ => {}
            }
        }
        None
    }

    /// Whether the capability admits `access`, without spending any budget: the
    /// check made before something preliminary is done on an operation's behalf,
    /// such as asking the filesystem where a path leads.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] explaining which limit refuses it.
    pub fn check(&self, id: CapId, access: Access) -> Result<(), Denial> {
        if self.is_revoked(id) {
            return Err(Denial::Revoked {
                name: self.name_of(id).to_string(),
            });
        }
        self.scope_denial(id, access).map_or(Ok(()), Err)
    }

    /// Whether `place`, a path as written, is beneath a location the capability may
    /// reach in some way, at every limit on its chain. Narrowing to a directory
    /// outside that reaches nothing, whatever is there.
    #[must_use]
    pub fn reaches(&self, id: CapId, place: &Path) -> bool {
        !self.is_revoked(id)
            && self.chain(id).all(|(_, cap)| match &cap.limit {
                Some(Limit::Roots(roots)) => roots.iter().any(|root| beneath(place, &root.lexical)),
                _ => true,
            })
    }

    /// Authorize one operation, consuming budget if the capability is metered.
    ///
    /// This is the single choke point: every capability operation goes through here
    /// before anything reaches the world.
    ///
    /// # Errors
    ///
    /// Returns the [`Denial`] explaining which limit refused the operation.
    pub fn authorize(&mut self, id: CapId, access: Access) -> Result<(), Denial> {
        if self.is_revoked(id) {
            return Err(Denial::Revoked {
                name: self.name_of(id).to_string(),
            });
        }
        if let Some(denial) = self.scope_denial(id, access) {
            return Err(denial);
        }
        // Charge every metered capability on the derivation chain, so a budget cannot
        // be evaded by deriving a fresh unmetered child.
        let metered: Vec<CapId> = self
            .chain(id)
            .filter(|(_, cap)| cap.remaining.is_some())
            .map(|(id, _)| id)
            .collect();
        if let Some(spent) = metered
            .iter()
            .find(|&&id| self.caps[id].remaining == Some(0))
        {
            return Err(Denial::BudgetExhausted {
                name: self.caps[*spent].name.clone(),
                granted: self.caps[*spent].granted,
                at: *spent,
            });
        }
        for id in metered {
            let cap = &mut self.caps[id];
            cap.remaining = cap.remaining.map(|r| r.saturating_sub(1));
        }
        Ok(())
    }

    /// Remaining budget, for reporting.
    #[must_use]
    pub fn remaining(&self, id: CapId) -> Option<u64> {
        self.caps.get(id).and_then(|c| c.remaining)
    }

    /// The budgets a capability was metered with, whichever it has: uses, tokens, and
    /// money in nanodollars. A refusal by one of them is answered with the least it
    /// would have had to be.
    #[must_use]
    pub fn metered_with(&self, id: CapId) -> Budgets {
        self.caps
            .get(id)
            .map_or_else(Budgets::default, |cap| Budgets {
                uses: cap.budget,
                tokens: cap.spend.0,
                nanodollars: cap.spend.1,
            })
    }
}

/// The budgets one capability was metered with: whichever were set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Budgets {
    /// The most operations.
    pub uses: Option<u64>,
    /// The most model tokens.
    pub tokens: Option<u64>,
    /// The most money, in nanodollars.
    pub nanodollars: Option<u64>,
}

/// The host of a URL or bare host name, for a capability a module declares, whose
/// operations the broker knows only by their arguments.
///
/// Deliberately tiny and lenient: it finds a host to hold against a narrowing. The
/// prelude's `Net` does not use it — its URLs are parsed strictly (see [`crate::url`])
/// because there the answer decides what is contacted.
#[must_use]
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|s| !s.is_empty())?;
    // Strip userinfo and port; neither participates in an allowlist decision.
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    Some(
        authority
            .split_once(':')
            .map_or(authority, |(h, _)| h)
            .to_ascii_lowercase(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(host: &str) -> Access<'_> {
        Access::Host { host, port: None }
    }

    fn hosts(names: &[&str]) -> Limit {
        Limit::Hosts(names.iter().map(ToString::to_string).collect())
    }

    fn root(path: &str, read: bool, write: bool) -> Root {
        Root {
            lexical: PathBuf::from(path),
            real: PathBuf::from(path),
            written: path.to_string(),
            read,
            write,
        }
    }

    fn reading(path: &str) -> Access<'_> {
        Access::Path {
            real: Path::new(path),
            written: path,
            write: false,
        }
    }

    fn writing(path: &str) -> Access<'_> {
        Access::Path {
            real: Path::new(path),
            written: path,
            write: true,
        }
    }

    /// Random derivation trees over a small world of hosts and directories, with the
    /// seeded generator a run uses for `random`: the same trees every time.
    struct Trees {
        rng: crate::effects::SplitMix64,
    }

    const HOSTS: [&str; 4] = ["a.example", "b.example", "c.example", "d.example"];
    const DIRS: [&str; 5] = ["/w", "/w/in", "/w/in/deep", "/w/out", "/elsewhere"];

    impl Trees {
        fn pick(&mut self, n: usize) -> usize {
            let bound = i64::try_from(n).expect("a small bound");
            usize::try_from(self.rng.next_int(bound)).expect("non-negative")
        }

        /// A root the operator might grant, or an unrestricted one.
        fn root(&mut self, broker: &mut Broker) -> CapId {
            match self.pick(3) {
                0 => broker.root("Any"),
                1 => {
                    let some: Vec<&str> = HOSTS
                        .iter()
                        .copied()
                        .filter(|_| self.pick(2) == 0)
                        .collect();
                    broker.grant("Net", Some(hosts(&some)))
                }
                _ => {
                    let mut roots = Vec::new();
                    for dir in DIRS {
                        if self.pick(3) == 0 {
                            roots.push(root(dir, self.pick(2) == 0, self.pick(2) == 0));
                        }
                    }
                    broker.grant("Fs", Some(Limit::Roots(roots)))
                }
            }
        }

        /// One step of what a program can do with a capability it holds.
        fn derive(&mut self, broker: &mut Broker, from: CapId) -> CapId {
            match self.pick(4) {
                0 => {
                    let some: Vec<String> = HOSTS
                        .iter()
                        .filter(|_| self.pick(2) == 0)
                        .map(ToString::to_string)
                        .collect();
                    broker.narrow(from, &some)
                }
                1 => broker.confine(from, root(DIRS[self.pick(DIRS.len())], true, true)),
                2 => broker.read_only(from),
                _ => broker.meter(from, 1 + self.pick(3) as u64),
            }
        }

        fn access(&mut self) -> (usize, bool, bool) {
            (
                self.pick(HOSTS.len().max(DIRS.len())),
                self.pick(2) == 0,
                self.pick(2) == 0,
            )
        }
    }

    /// Whether the capability admits the access: a host, or a path read or written.
    fn admits(broker: &Broker, id: CapId, (which, is_host, write): (usize, bool, bool)) -> bool {
        if is_host {
            broker.check(id, host(HOSTS[which % HOSTS.len()])).is_ok()
        } else {
            let path = format!("{}/file", DIRS[which % DIRS.len()]);
            let access = Access::Path {
                real: Path::new(&path),
                written: &path,
                write,
            };
            broker.check(id, access).is_ok()
        }
    }

    #[test]
    fn a_derived_capability_admits_nothing_an_ancestor_refuses() {
        // Monotone attenuation, over 2,000 random trees: whatever a capability admits,
        // every capability it was derived from admits too.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(14),
        };
        let mut compared = 0;
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let mut held = vec![trees.root(&mut broker)];
            for _ in 0..6 {
                let from = held[trees.pick(held.len())];
                held.push(trees.derive(&mut broker, from));
            }
            for _ in 0..12 {
                let access = trees.access();
                for &id in &held {
                    if !admits(&broker, id, access) {
                        continue;
                    }
                    for (ancestor, _) in broker.chain(id) {
                        assert!(
                            admits(&broker, ancestor, access),
                            "#{id} admits {access:?} and its ancestor #{ancestor} does not: {:?}",
                            broker.lineage(id)
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert!(
            compared > 10_000,
            "the trees admit enough to compare: {compared}"
        );
    }

    #[test]
    fn a_revocation_takes_the_whole_subtree_and_nothing_else() {
        // Total revocation, over 2,000 random trees: once a capability is revoked,
        // it and everything derived from it admit nothing, and the rest are as they
        // were.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(15),
        };
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let mut held = vec![trees.root(&mut broker)];
            for _ in 0..7 {
                let from = held[trees.pick(held.len())];
                held.push(trees.derive(&mut broker, from));
            }
            let accesses: Vec<_> = (0..10).map(|_| trees.access()).collect();
            let before: Vec<Vec<bool>> = held
                .iter()
                .map(|&id| accesses.iter().map(|&a| admits(&broker, id, a)).collect())
                .collect();
            let revoked = held[trees.pick(held.len())];
            broker.revoke(revoked);
            for (index, &id) in held.iter().enumerate() {
                let beneath = broker.chain(id).any(|(ancestor, _)| ancestor == revoked);
                for (which, &access) in accesses.iter().enumerate() {
                    let now = admits(&broker, id, access);
                    if beneath {
                        assert!(
                            !now,
                            "#{id} is beneath the revoked #{revoked} and still admits"
                        );
                        assert!(broker.authorize(id, Access::Operation).is_err());
                    } else {
                        assert_eq!(now, before[index][which], "#{id} is not beneath #{revoked}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_unrestricted_root_reaches_anything() {
        let mut b = Broker::new();
        let root = b.root("Net");
        assert!(b.authorize(root, host("anywhere.example")).is_ok());
    }

    #[test]
    fn narrowing_restricts_and_cannot_be_widened() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["api.weather.gov".to_string()]);
        assert!(b.authorize(narrow, host("api.weather.gov")).is_ok());
        assert!(b.authorize(narrow, host("evil.example")).is_err());

        // Attempting to widen by re-narrowing with a broader list gains nothing.
        let widened = b.narrow(narrow, &["evil.example".to_string()]);
        assert!(
            b.authorize(widened, host("evil.example")).is_err(),
            "attenuation must be strictly weakening"
        );
    }

    #[test]
    fn a_grant_bounds_everything_derived_from_it() {
        let mut b = Broker::new();
        let granted = b.grant("Net", Some(hosts(&["api.example", "local.example:8080"])));
        assert!(b.authorize(granted, host("api.example")).is_ok());
        let with_port = |host, port| Access::Host {
            host,
            port: Some(port),
        };
        assert!(b.authorize(granted, with_port("api.example", 8443)).is_ok());
        assert!(b
            .authorize(granted, with_port("local.example", 8080))
            .is_ok());

        // A port-specific grant is for that port; the denial names what to grant.
        let denial = b
            .authorize(granted, with_port("local.example", 9090))
            .unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=local.example:9090")
        );

        // Narrowing to a host the grant does not include reaches nothing, and the
        // limit that refuses is the grant, so the denial says which grant is missing.
        let wider = b.narrow(granted, &["evil.example".to_string()]);
        let denial = b.authorize(wider, host("evil.example")).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=evil.example")
        );
    }

    #[test]
    fn a_narrowing_that_refuses_names_no_grant() {
        // The operator granted both hosts; the program chose to hold only one. No
        // flag changes that, so none is suggested.
        let mut b = Broker::new();
        let granted = b.grant("Net", Some(hosts(&["a.example", "b.example"])));
        let narrow = b.narrow(granted, &["a.example".to_string()]);
        let denial = b.authorize(narrow, host("b.example")).unwrap_err();
        assert_eq!(denial.grant_flag(), None);
        assert!(
            denial.to_string().contains("allowed: a.example"),
            "{denial}"
        );
    }

    #[test]
    fn a_capability_granted_nothing_reaches_nothing() {
        let mut b = Broker::new();
        let dead = b.grant("Net", Some(hosts(&[])));
        let denial = b.authorize(dead, host("a.example")).unwrap_err();
        assert_eq!(denial.to_string(), "this run was not granted `Net`");
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net=a.example")
        );
    }

    #[test]
    fn paths_are_admitted_beneath_a_root_in_its_mode() {
        let mut b = Broker::new();
        let roots = Limit::Roots(vec![
            root("/work/data", true, false),
            root("/work/out", true, true),
        ]);
        let fs = b.grant("Fs", Some(roots));
        assert!(b.authorize(fs, reading("/work/data/a.csv")).is_ok());
        assert!(
            b.authorize(fs, reading("/work/data")).is_ok(),
            "the root itself"
        );
        assert!(b.authorize(fs, writing("/work/out/deep/r.txt")).is_ok());

        let denial = b.authorize(fs, writing("/work/data/a.csv")).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant fs.write=/work/data/a.csv")
        );
        assert!(b.authorize(fs, reading("/work/secret")).is_err());
        // A sibling whose name merely starts the same way is not beneath the root.
        assert!(b.authorize(fs, reading("/work/data-private/x")).is_err());
    }

    #[test]
    fn confining_and_read_only_only_ever_weaken() {
        let mut b = Broker::new();
        let fs = b.grant(
            "Fs",
            Some(Limit::Roots(vec![root("/work/out", true, true)])),
        );

        let reports = b.confine(fs, root("/work/out/reports", true, true));
        assert!(b.authorize(reports, writing("/work/out/reports/a")).is_ok());
        let denial = b
            .authorize(reports, writing("/work/out/other"))
            .unwrap_err();
        assert_eq!(denial.grant_flag(), None, "the program's own confinement");

        // Confining to somewhere the parent cannot reach reaches nothing.
        let escaped = b.confine(fs, root("/etc", true, true));
        assert!(b.authorize(escaped, reading("/etc/passwd")).is_err());

        let frozen = b.read_only(fs);
        assert!(b.authorize(frozen, reading("/work/out/a")).is_ok());
        assert!(matches!(
            b.authorize(frozen, writing("/work/out/a")),
            Err(Denial::ReadOnly { .. })
        ));
    }

    #[test]
    fn a_path_is_held_to_the_grant_as_written_before_it_is_resolved() {
        let mut b = Broker::new();
        // The granted directory is reached through a link: written `/work/data`,
        // really `/mnt/data`.
        let grant = Root {
            lexical: PathBuf::from("/work/data"),
            real: PathBuf::from("/mnt/data"),
            written: "data".to_string(),
            read: true,
            write: false,
        };
        let fs = b.grant("Fs", Some(Limit::Roots(vec![grant])));
        let written = |place| Access::Written {
            place: Path::new(place),
            written: place,
            write: false,
        };
        assert!(b.check(fs, written("/work/data/a.csv")).is_ok());
        assert!(b.check(fs, written("/work/secret")).is_err());
        assert!(b.check(fs, written("//attacker.example/share/x")).is_err());
        // The second half is the real location, held against the real root.
        assert!(b.authorize(fs, reading("/mnt/data/a.csv")).is_ok());
        assert!(b.authorize(fs, reading("/work/data/a.csv")).is_err());

        assert!(b.reaches(fs, Path::new("/work/data/sub")));
        assert!(!b.reaches(fs, Path::new("/etc")));
        // `check` spends nothing.
        let metered = b.meter(fs, 1);
        assert!(b.check(metered, written("/work/data/a.csv")).is_ok());
        assert_eq!(b.remaining(metered), Some(1));
    }

    #[test]
    fn metering_is_consumed_and_then_denies() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 2);
        assert!(b.authorize(metered, Access::Operation).is_ok());
        assert!(b.authorize(metered, Access::Operation).is_ok());
        assert!(matches!(
            b.authorize(metered, Access::Operation),
            Err(Denial::BudgetExhausted { .. })
        ));
    }

    #[test]
    fn a_budget_cannot_be_evaded_by_deriving_a_child() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 1);
        let child = b.narrow(metered, &["a.example".to_string()]);
        assert!(b.authorize(child, host("a.example")).is_ok());
        assert!(
            b.authorize(child, host("a.example")).is_err(),
            "the parent's budget must still bind"
        );
        // Nor by re-metering with a bigger budget.
        let generous = b.meter(metered, 100);
        assert!(b.authorize(generous, Access::Operation).is_err());
    }

    #[test]
    fn a_refused_operation_spends_no_budget() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let metered = b.meter(root, 1);
        let narrow = b.narrow(metered, &["a.example".to_string()]);
        assert!(b.authorize(narrow, host("b.example")).is_err());
        assert_eq!(b.remaining(metered), Some(1));
    }

    #[test]
    fn revoking_kills_the_whole_subtree() {
        let mut b = Broker::new();
        let root = b.root("Net");
        let narrow = b.narrow(root, &["a.example".to_string()]);
        let grandchild = b.narrow(narrow, &["a.example".to_string()]);
        assert!(b.authorize(grandchild, host("a.example")).is_ok());
        b.revoke(narrow);
        assert!(matches!(
            b.authorize(grandchild, host("a.example")),
            Err(Denial::Revoked { .. })
        ));
        assert!(
            b.authorize(root, host("a.example")).is_ok(),
            "the parent lives"
        );
    }

    #[test]
    fn host_extraction_handles_the_shapes_that_matter() {
        assert_eq!(
            host_of("https://api.weather.gov/obs/PDX").as_deref(),
            Some("api.weather.gov")
        );
        assert_eq!(
            host_of("http://Example.COM:8080/x").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("https://user@host.example/p").as_deref(),
            Some("host.example")
        );
        assert_eq!(
            host_of("api.weather.gov").as_deref(),
            Some("api.weather.gov")
        );
        assert_eq!(host_of(""), None);
    }

    #[test]
    fn a_lineage_reads_from_the_grant_down() {
        let mut b = Broker::new();
        let fs = b.grant(
            "Fs",
            Some(Limit::Roots(vec![
                root("data", true, false),
                root("out", true, true),
            ])),
        );
        let reports = b.confine(fs, root("out/reports", true, true));
        let frozen = b.read_only(reports);
        let metered = b.meter(frozen, 20);
        assert_eq!(
            b.lineage(metered),
            [
                "#0 `Fs` granted for data (read), out (read, write)",
                "#1 confined to out/reports (read, write)",
                "#2 made read-only",
                "#3 metered to 20 uses",
            ]
        );

        let net = b.grant("Net", None);
        let narrow = b.narrow(net, &["API.example".to_string()]);
        assert_eq!(
            b.lineage(narrow),
            ["#4 `Net` granted in full", "#5 narrowed to api.example"]
        );
        let declared = b.root("Mail");
        assert_eq!(
            b.lineage(declared),
            ["#6 `Mail` minted for the entry point"]
        );
        let withheld = b.grant("Net", Some(Limit::Hosts(BTreeSet::new())));
        assert_eq!(b.lineage(withheld), ["#7 `Net` not granted"]);
    }

    // --- Models -------------------------------------------------------------------

    const HAIKU: &str = "anthropic/claude-haiku-5-5";
    const OPUS: &str = "anthropic/claude-opus-5-5";

    fn models(names: &[&str]) -> Limit {
        Limit::Models(names.iter().map(ToString::to_string).collect())
    }

    fn named(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_call_goes_to_the_one_model_every_limit_names() {
        let mut b = Broker::new();
        let one = b.grant("Model", Some(models(&[HAIKU])));
        assert_eq!(b.model_for(one).as_deref(), Ok(HAIKU));

        // Several: the broker does not choose, and says how the program does.
        let two = b.grant("Model", Some(models(&[HAIKU, OPUS])));
        assert_eq!(
            b.model_for(two),
            Err(Denial::SeveralModels {
                name: "Model".to_string(),
                models: named(&[HAIKU, OPUS]),
            })
        );
        let strong = b.narrow_models(two, &named(&[OPUS]));
        assert_eq!(b.model_for(strong).as_deref(), Ok(OPUS));
        // What a narrowing names beyond the grant is not there to call.
        let hopeful = b.narrow_models(two, &named(&[OPUS, "anthropic/claude-fable-5-2"]));
        assert_eq!(b.model_for(hopeful).as_deref(), Ok(OPUS));

        // Narrowing to a model the grant lacks: the grant refuses, and names the flag.
        let outside = b.narrow_models(one, &named(&[OPUS]));
        let denial = b.model_for(outside).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant model=anthropic/claude-opus-5-5")
        );
        // Narrowing back out to one given up: the narrowing refuses, and no flag helps.
        let back = b.narrow_models(strong, &named(&[HAIKU]));
        let denial = b.model_for(back).unwrap_err();
        assert!(
            matches!(&denial, Denial::ModelNotAllowed { granted: false, model, .. } if model == HAIKU),
            "{denial:?}"
        );
        assert_eq!(denial.grant_flag(), None);

        // Nothing granted, and narrowed to nothing.
        let withheld = b.grant("Model", Some(models(&[])));
        let denial = b.model_for(withheld).unwrap_err();
        assert_eq!(denial.to_string(), "this run was not granted `Model`");
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant model=<provider>/<id>")
        );
        let none = b.narrow_models(one, &[]);
        assert_eq!(
            b.model_for(none).unwrap_err().to_string(),
            "capability `Model` was narrowed to no model"
        );

        // Revoked: nothing, whatever it names.
        b.revoke(two);
        assert_eq!(
            b.model_for(strong),
            Err(Denial::Revoked {
                name: "Model".to_string()
            })
        );
        // A model's name is not a host's: a `Net` limit says nothing about a model.
        let net = b.grant("Net", Some(hosts(&["a.example"])));
        assert!(b.check(net, Access::Model { id: HAIKU }).is_ok());
        assert_eq!(b.models(net), Vec::<String>::new());
    }

    #[test]
    fn a_budget_of_tokens_or_money_admits_only_what_it_covers() {
        let mut b = Broker::new();
        let model = b.grant("Model", Some(models(&[HAIKU])));
        let task = b.meter_spend(model, None, Some(1_000), Some(50_000));
        let step = b.meter_spend(task, Some(2), Some(400), None);

        // Admitting spends nothing.
        assert!(b.admit(step, HAIKU, 400, Some(50_000)).is_ok());
        assert!(b.admit(step, HAIKU, 400, Some(50_000)).is_ok());
        assert_eq!(b.spend_left(step), (Some(400), None));
        assert_eq!(b.spend_left(task), (Some(1_000), Some(50_000)));

        // The nearest budget that does not cover the call refuses it.
        assert_eq!(
            b.admit(step, HAIKU, 401, Some(1)),
            Err(Denial::OverBudget {
                name: "Model".to_string(),
                money: false,
                needs: 401,
                left: 400,
                granted: false,
                at: step,
            })
        );
        assert_eq!(
            b.admit(step, HAIKU, 1, Some(50_001)),
            Err(Denial::OverBudget {
                name: "Model".to_string(),
                money: true,
                needs: 50_001,
                left: 50_000,
                granted: false,
                at: task,
            })
        );
        // Money with no price to count it in: refused, with the flag that gives one.
        let denial = b.admit(step, HAIKU, 1, None).unwrap_err();
        assert_eq!(
            denial,
            Denial::Unpriced {
                name: "Model".to_string(),
                model: HAIKU.to_string(),
            }
        );
        assert!(denial
            .grant_flag()
            .is_some_and(|flag| flag.starts_with("--grant model.price=")));
        // With no budget of money on the chain, no price is needed.
        let unpriced = b.meter_spend(model, None, Some(10), None);
        assert!(b.admit(unpriced, HAIKU, 10, None).is_ok());

        // What a call used is charged to every budget above it.
        b.charge(step, 300, Some(20_000));
        assert_eq!(b.spend_left(step), (Some(100), None));
        assert_eq!(b.spend_left(task), (Some(700), Some(30_000)));
        // A sibling step starts with its own budget, inside what the task has left.
        let next = b.meter_spend(task, None, Some(900), None);
        assert!(b.admit(next, HAIKU, 700, Some(30_000)).is_ok());
        assert_eq!(
            b.admit(next, HAIKU, 701, Some(1)),
            Err(Denial::OverBudget {
                name: "Model".to_string(),
                money: false,
                needs: 701,
                left: 700,
                granted: false,
                at: task,
            })
        );
        // A service that reports more than there was leaves nothing, not a debt.
        b.charge(next, 5_000, Some(1_000_000));
        assert_eq!(b.spend_left(task), (Some(0), Some(0)));
        assert!(b.admit(step, HAIKU, 1, Some(1)).is_err());

        // A budget of calls is the use budget every capability has.
        assert!(b.authorize(step, Access::Model { id: HAIKU }).is_ok());
        assert!(b.authorize(step, Access::Model { id: HAIKU }).is_ok());
        assert_eq!(
            b.authorize(step, Access::Model { id: HAIKU }),
            Err(Denial::BudgetExhausted {
                name: "Model".to_string(),
                granted: false,
                at: step,
            })
        );
    }

    #[test]
    fn a_models_lineage_reads_from_the_grant_down() {
        let mut b = Broker::new();
        let model = b.grant("Model", Some(models(&[HAIKU, OPUS])));
        let cheap = b.narrow_models(model, &named(&[HAIKU]));
        let task = b.meter_spend(cheap, Some(20), Some(40_000), Some(400_000_000));
        let tokens = b.meter_spend(task, None, Some(500), None);
        assert_eq!(
            b.lineage(tokens),
            [
                "#0 `Model` granted for anthropic/claude-haiku-5-5, anthropic/claude-opus-5-5",
                "#1 narrowed to anthropic/claude-haiku-5-5",
                "#2 metered to 20 uses, 40000 tokens, $0.400000",
                "#3 metered to 500 tokens",
            ]
        );
        let withheld = b.grant("Model", Some(models(&[])));
        assert_eq!(b.lineage(withheld), ["#4 `Model` not granted"]);
    }

    const WORLD: [&str; 4] = ["p/a", "p/b", "p/c", "p/d"];

    #[test]
    fn a_model_call_is_within_every_limit_and_budget_above_it() {
        // Over 2,000 random trees of narrowings and budgets: a call is admitted only to
        // the one model every limit on its chain names, and what is charged through a
        // capability — by calls on it, or on anything derived from it — never passes a
        // budget it was given. The test keeps its own account beside the broker's.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(16),
        };
        let mut made = 0;
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let granted: BTreeSet<String> = WORLD
                .iter()
                .filter(|_| trees.pick(3) != 0)
                .map(ToString::to_string)
                .collect();
            let mut held = vec![broker.grant("Model", Some(Limit::Models(granted.clone())))];
            // For each capability: what it was limited to, what it was given to spend,
            // and which one it was derived from.
            let mut limits = vec![Some(granted)];
            let mut budgets: Vec<(Option<u64>, Option<u64>)> = vec![(None, None)];
            let mut parents: Vec<Option<usize>> = vec![None];
            for _ in 0..6 {
                let from = trees.pick(held.len());
                if trees.pick(2) == 0 {
                    let some: Vec<String> = WORLD
                        .iter()
                        .filter(|_| trees.pick(2) == 0)
                        .map(ToString::to_string)
                        .collect();
                    held.push(broker.narrow_models(held[from], &some));
                    limits.push(Some(some.into_iter().collect()));
                    budgets.push((None, None));
                } else {
                    let tokens = (trees.pick(2) == 0).then(|| 50 + trees.pick(400) as u64);
                    let money = (trees.pick(2) == 0).then(|| 1_000 + trees.pick(40_000) as u64);
                    held.push(broker.meter_spend(held[from], None, tokens, money));
                    limits.push(None);
                    budgets.push((tokens, money));
                }
                parents.push(Some(from));
            }
            let mut spent = vec![(0u64, 0u64); held.len()];
            for _ in 0..20 {
                let which = trees.pick(held.len());
                let mut chain = vec![which];
                while let Some(parent) = parents[chain[chain.len() - 1]] {
                    chain.push(parent);
                }
                let Ok(model) = broker.model_for(held[which]) else {
                    continue;
                };
                let every_limit_names: Vec<&str> = WORLD
                    .iter()
                    .copied()
                    .filter(|model| {
                        chain.iter().all(|&at| {
                            limits[at]
                                .as_ref()
                                .is_none_or(|limit| limit.contains(*model))
                        })
                    })
                    .collect();
                assert_eq!(every_limit_names, [model.as_str()]);

                let most = 10 + trees.pick(200) as u64;
                let price = 1 + trees.pick(100) as u64;
                let priced = trees.pick(4) != 0;
                let cost = priced.then_some(most * price);
                if broker.admit(held[which], &model, most, cost).is_err()
                    || broker
                        .authorize(held[which], Access::Model { id: &model })
                        .is_err()
                {
                    continue;
                }
                // What a call uses is no more than the most it could have.
                let used = trees.pick(usize::try_from(most).expect("small") + 1) as u64;
                broker.charge(held[which], used, priced.then_some(used * price));
                for &at in &chain {
                    spent[at].0 += used;
                    if priced {
                        spent[at].1 += used * price;
                    }
                }
                made += 1;
            }
            for (at, (tokens, money)) in budgets.iter().enumerate() {
                if let Some(tokens) = tokens {
                    assert!(
                        spent[at].0 <= *tokens,
                        "{} tokens went through a budget of {tokens}: {:?}",
                        spent[at].0,
                        broker.lineage(held[at])
                    );
                }
                if let Some(money) = money {
                    assert!(
                        spent[at].1 <= *money,
                        "{} nanodollars went through a budget of {money}: {:?}",
                        spent[at].1,
                        broker.lineage(held[at])
                    );
                }
            }
        }
        assert!(made > 3_000, "enough calls were made to compare: {made}");
    }

    // --- Narrowing by what an operation is given ------------------------------------

    fn text(value: &str) -> Exact {
        Exact::Str(value.to_string())
    }

    fn only(parameter: &str, values: &[Exact]) -> BTreeMap<String, BTreeSet<Exact>> {
        BTreeMap::from([(parameter.to_string(), values.iter().cloned().collect())])
    }

    /// The arguments of an operation whose parameters are `repo` and `number`.
    fn issue(repo: &str, number: i64) -> Vec<(&'static str, Given)> {
        vec![
            ("repo", Given::Value(text(repo))),
            ("number", Given::Value(Exact::Int(number))),
        ]
    }

    fn method(method: &str) -> Access<'_> {
        Access::Method { method }
    }

    #[test]
    fn a_method_limit_admits_only_the_methods_it_names() {
        let mut b = Broker::new();
        let net = b.grant("Net", Some(hosts(&["api.example"])));
        // No limit on methods: any.
        assert!(b.check(net, method("DELETE")).is_ok());

        let reader = b.narrow_methods(net, &["get".to_string()]);
        assert!(b.check(reader, method("GET")).is_ok());
        let denial = b.check(reader, method("POST")).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "capability `Net` does not authorize `POST` requests (allowed: GET)"
        );
        assert_eq!(
            denial.grant_flag(),
            None,
            "the program narrowed it, not the operator"
        );
        // A method limit says nothing about where a request goes, and a host limit
        // nothing about its method.
        assert!(b.check(reader, host("api.example")).is_ok());
        assert!(b.check(reader, host("evil.example")).is_err());

        // Narrowing again cannot bring a method back.
        let wider = b.narrow_methods(reader, &["GET".to_string(), "POST".to_string()]);
        assert!(b.check(wider, method("GET")).is_ok());
        assert!(b.check(wider, method("POST")).is_err());

        // The operator's limit is said to be the operator's, with the flag that would
        // widen it.
        let granted = b.narrow_methods(net, &["GET".to_string(), "PATCH".to_string()]);
        b.by_operator(granted);
        let denial = b.check(granted, method("DELETE")).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "this run's grant of `Net` does not authorize `DELETE` requests (granted: GET, PATCH)"
        );
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net.methods=GET,PATCH,DELETE")
        );
        assert_eq!(
            b.lineage(granted),
            [
                "#0 `Net` granted for api.example",
                "#3 limited by the operator to GET, PATCH"
            ]
        );
        assert_eq!(b.lineage(reader)[1], "#1 narrowed to GET");
    }

    #[test]
    fn an_argument_limit_admits_only_the_values_it_names_exactly() {
        let mut b = Broker::new();
        let issues = b.root("Issues");
        let mine = b.narrow_args(issues, only("repo", &[text("satchel/wyrd")]));
        let admits = |b: &Broker, id, given: &[(&str, Given)]| {
            b.check(
                id,
                Access::Args {
                    operation: "comment",
                    given,
                },
            )
        };
        assert!(admits(&b, mine, &issue("satchel/wyrd", 7)).is_ok());
        // Any other spelling is another value.
        for other in [
            "satchel/other",
            "Satchel/Wyrd",
            "satchel/wyrd/",
            " satchel/wyrd",
            "satchel/wyrd/../other",
            "satchel%2Fwyrd",
            "",
        ] {
            let denial = admits(&b, mine, &issue(other, 7)).unwrap_err();
            assert!(
                matches!(&denial, Denial::ArgNotAllowed { parameter, .. } if parameter == "repo"),
                "{other}: {denial:?}"
            );
        }
        let denial = admits(&b, mine, &issue("satchel/other", 7)).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "capability `Issues` is narrowed to `repo: \"satchel/wyrd\"`, and `comment` was \
             given `repo: \"satchel/other\"`"
        );
        assert_eq!(denial.grant_flag(), None);
        // A value of another kind is not the value: the number 7 is not the text "7",
        // and a list holding the value is not the value.
        let kinds = [
            Given::Value(Exact::Int(7)),
            Given::Other("a List".to_string()),
            Given::Nothing,
        ];
        for given in kinds {
            let passed = [("repo", given.clone())];
            assert!(admits(&b, mine, &passed).is_err(), "{given:?}");
        }

        // An operation that takes no `repo` cannot be held to one, so it is refused.
        let search = [("query", Given::Value(text("crash")))];
        let denial = b
            .check(
                mine,
                Access::Args {
                    operation: "search",
                    given: &search,
                },
            )
            .unwrap_err();
        assert_eq!(
            denial.to_string(),
            "capability `Issues` is narrowed by `repo`, and `search` takes no `repo`, so it \
             cannot be held to that"
        );

        // Several values, and a second parameter: every limit has to admit its own.
        let either = b.narrow_args(
            issues,
            only("repo", &[text("satchel/wyrd"), text("satchel/weft")]),
        );
        let seventh = b.narrow_args(either, only("number", &[Exact::Int(7)]));
        assert!(admits(&b, seventh, &issue("satchel/weft", 7)).is_ok());
        assert!(admits(&b, seventh, &issue("satchel/weft", 8)).is_err());
        assert!(admits(&b, seventh, &issue("satchel/other", 7)).is_err());
        assert!(b.narrowed_by_argument(seventh));
        assert!(!b.narrowed_by_argument(issues));
        assert_eq!(
            b.lineage(seventh),
            [
                "#0 `Issues` minted for the entry point",
                "#2 narrowed to repo: \"satchel/weft\" or \"satchel/wyrd\"",
                "#3 narrowed to number: 7",
            ]
        );
    }

    #[test]
    fn narrowing_by_argument_only_ever_shrinks_and_the_operators_names_its_flag() {
        let mut b = Broker::new();
        let issues = b.root("Issues");
        let mine = b.narrow_args(issues, only("repo", &[text("satchel/wyrd")]));
        let list = |b: &Broker, id, repo: &str| {
            let given = [("repo", Given::Value(text(repo)))];
            b.check(
                id,
                Access::Args {
                    operation: "list",
                    given: &given,
                },
            )
        };
        // Narrowing again to another value reaches nothing: one limit refuses the new
        // value and the other the old.
        let other = b.narrow_args(mine, only("repo", &[text("satchel/other")]));
        assert!(list(&b, other, "satchel/other").is_err());
        assert!(list(&b, other, "satchel/wyrd").is_err());
        // Naming more than the parent has gains nothing.
        let both = b.narrow_args(
            mine,
            only("repo", &[text("satchel/wyrd"), text("satchel/other")]),
        );
        assert!(list(&b, both, "satchel/wyrd").is_ok());
        assert!(list(&b, both, "satchel/other").is_err());
        // Revoking the narrowed capability kills what was derived from it.
        b.revoke(mine);
        assert!(list(&b, both, "satchel/wyrd").is_err());
        assert!(
            list(&b, issues, "anything").is_ok(),
            "the root is untouched"
        );

        // The operator's narrowing reads as theirs.
        let held = b.narrow_args(issues, only("repo", &[text("satchel/wyrd")]));
        b.by_operator(held);
        let denial = list(&b, held, "satchel/other").unwrap_err();
        assert_eq!(
            denial.to_string(),
            "this run's grant of `Issues` is for `repo: \"satchel/wyrd\"`, and `list` was given \
             `repo: \"satchel/other\"`"
        );
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant Issues.repo=satchel/other")
        );
        assert_eq!(
            b.lineage(held)[1],
            "#4 limited by the operator to repo: \"satchel/wyrd\""
        );
        let refused = denial.refused();
        assert_eq!(
            (refused.limit, refused.set_by, refused.asked.as_str()),
            ("argument", "operator", "list(repo: \"satchel/other\")")
        );
    }

    #[test]
    fn a_budget_the_operator_set_names_the_flag_that_would_raise_it() {
        let mut b = Broker::new();
        let net = b.grant("Net", None);
        let few = b.meter(net, 1);
        b.by_operator(few);
        assert!(b.authorize(few, host("a.example")).is_ok());
        let denial = b.authorize(few, host("a.example")).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "this run's budget for `Net` is exhausted"
        );
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant net.requests=<a larger budget>")
        );
        assert_eq!(b.lineage(few)[1], "#1 limited by the operator to 1 uses");

        let model = b.grant("Model", Some(models(&[HAIKU])));
        let capped = b.meter_spend(model, Some(5), Some(100), Some(1_000));
        b.by_operator(capped);
        let denial = b.admit(capped, HAIKU, 101, Some(1)).unwrap_err();
        assert!(
            denial
                .to_string()
                .starts_with("this run's grant of `Model` has 100 tokens left of its budget"),
            "{denial}"
        );
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant model.tokens=<a larger budget>")
        );
        let denial = b.admit(capped, HAIKU, 1, Some(1_001)).unwrap_err();
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant model.usd=<a larger budget>")
        );
        // A program's own budget inside it still reads as the program's.
        let step = b.meter_spend(capped, None, Some(10), None);
        let denial = b.admit(step, HAIKU, 11, Some(1)).unwrap_err();
        assert!(denial
            .to_string()
            .starts_with("capability `Model` has 10 tokens left"));
        assert_eq!(denial.grant_flag(), None);
    }

    const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
    const REPOS: [&str; 4] = ["a/one", "a/two", "b/one", "b/two"];

    #[test]
    fn what_a_narrowed_capability_may_be_given_every_ancestor_may() {
        // Monotone attenuation for the limits on what an operation is given, over
        // 2,000 random trees of narrowings by method, by repository, and by number:
        // whatever a capability admits, every capability it was derived from admits.
        let mut trees = Trees {
            rng: crate::effects::SplitMix64::new(17),
        };
        let mut compared = 0;
        for _ in 0..2_000 {
            let mut broker = Broker::new();
            let mut held = vec![broker.root("Issues")];
            for _ in 0..6 {
                let from = held[trees.pick(held.len())];
                let derived = match trees.pick(3) {
                    0 => {
                        let some: Vec<String> = METHODS
                            .iter()
                            .filter(|_| trees.pick(2) == 0)
                            .map(ToString::to_string)
                            .collect();
                        broker.narrow_methods(from, &some)
                    }
                    1 => {
                        let some: Vec<Exact> = REPOS
                            .iter()
                            .filter(|_| trees.pick(2) == 0)
                            .map(|repo| text(repo))
                            .collect();
                        broker.narrow_args(from, only("repo", &some))
                    }
                    _ => {
                        let some: Vec<Exact> = (0..3)
                            .filter(|_| trees.pick(2) == 0)
                            .map(Exact::Int)
                            .collect();
                        broker.narrow_args(from, only("number", &some))
                    }
                };
                held.push(derived);
            }
            for _ in 0..12 {
                let asked_method = METHODS[trees.pick(METHODS.len())];
                let repo = REPOS[trees.pick(REPOS.len())];
                let number = i64::try_from(trees.pick(3)).expect("small");
                // An operation with both parameters, or one with only the first.
                let both = trees.pick(4) != 0;
                let mut given = vec![("repo", Given::Value(text(repo)))];
                if both {
                    given.push(("number", Given::Value(Exact::Int(number))));
                }
                let accesses = [
                    method(asked_method),
                    Access::Args {
                        operation: "comment",
                        given: &given,
                    },
                ];
                for access in accesses {
                    for &id in &held {
                        if broker.check(id, access).is_err() {
                            continue;
                        }
                        for (ancestor, _) in broker.chain(id) {
                            assert!(
                                broker.check(ancestor, access).is_ok(),
                                "#{id} admits {access:?} and its ancestor #{ancestor} does not: \
                                 {:?}",
                                broker.lineage(id)
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert!(
            compared > 10_000,
            "the trees admit enough to compare: {compared}"
        );
    }

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_declassify_takes_off_only_the_labels_every_limit_on_its_chain_names() {
        let mut b = Broker::new();
        let covers = labels(&["internal", "pii"]).into_iter().collect();
        let granted = b.grant("Declassify", Some(Limit::Labels(covers)));
        let take = |b: &Broker, id, off: &[&str]| {
            let off = labels(off);
            b.check(id, Access::Declassify { labels: &off })
        };
        assert!(take(&b, granted, &["pii"]).is_ok());
        assert!(take(&b, granted, &["internal", "pii"]).is_ok());
        assert!(take(&b, granted, &[]).is_ok());
        let denial = take(&b, granted, &["pii", "secret"]).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "this run's grant of `Declassify` does not authorize taking `secret` off a value \
             (granted: internal, pii)"
        );
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant declassify=secret")
        );
        let refused = denial.refused();
        assert_eq!(
            (refused.limit, refused.set_by, refused.asked.as_str()),
            ("label", "operator", "secret")
        );

        // A narrowing only ever shrinks, and names no flag: it is the program's own.
        let only_pii = b.narrow_labels(granted, &labels(&["pii"]));
        assert!(take(&b, only_pii, &["pii"]).is_ok());
        let denial = take(&b, only_pii, &["internal"]).unwrap_err();
        assert_eq!(
            denial.to_string(),
            "capability `Declassify` does not authorize taking `internal` off a value \
             (allowed: pii)"
        );
        assert_eq!(denial.grant_flag(), None);
        let wider = b.narrow_labels(only_pii, &labels(&["pii", "secret"]));
        assert!(take(&b, wider, &["pii"]).is_ok());
        assert!(take(&b, wider, &["secret"]).is_err());
        assert!(take(&b, wider, &["internal"]).is_err());
        assert_eq!(
            b.lineage(wider),
            [
                "#0 `Declassify` granted for internal, pii",
                "#1 narrowed to pii",
                "#2 narrowed to pii, secret"
            ]
        );

        // One that covers nothing takes nothing off, even where there is nothing to take.
        let withheld = b.grant("Declassify", Some(Limit::Labels(BTreeSet::new())));
        let denial = take(&b, withheld, &[]).unwrap_err();
        assert_eq!(denial.to_string(), "this run was not granted `Declassify`");
        assert_eq!(
            denial.grant_flag().as_deref(),
            Some("--grant declassify=<label>")
        );
        assert_eq!(b.lineage(withheld), ["#3 `Declassify` not granted"]);
        let none = b.narrow_labels(granted, &[]);
        assert_eq!(
            take(&b, none, &[]).unwrap_err().to_string(),
            "capability `Declassify` was narrowed to no label"
        );

        // Revoking the grant kills what was derived from it.
        b.revoke(granted);
        assert!(matches!(
            take(&b, only_pii, &["pii"]),
            Err(Denial::Revoked { .. })
        ));
    }
}

//! What a run came to, as a report reads it (M23). A run made in this process and one
//! made inside a WebAssembly component are reported alike: the component hands its
//! outcome back as this data, and the report is written from the data either way.

use serde::{Deserialize, Serialize};
use wyrd_syntax::{Repair, Span};

use crate::{ActorStats, EvalError, NativeStats, Run, RuntimeError};

/// A run's outcome, as data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Outcome {
    /// The entry point gave back a value.
    Finished(Finished),
    /// The run stopped with a runtime error.
    Failed(Failure),
}

/// A run that finished.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finished {
    /// The value, as it prints.
    pub shown: String,
    /// The value, in its `--json` shape.
    pub value: serde_json::Value,
    /// Lines written by `io.print`, in order.
    pub output: Vec<String>,
    /// The number of effect performances that reached a handler.
    pub performances: u64,
    /// How the run's calls of compiled code went.
    pub native: NativeStats,
    /// What the run's actors did (M24).
    #[serde(default)]
    pub actors: ActorStats,
}

/// A run that stopped with a runtime error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// The error's code (`W3001`, `W2108`, …).
    pub code: String,
    /// The error, as it prints.
    pub message: String,
    /// Where in the program it stopped.
    pub span: Span,
    /// Lines written by `io.print` before it stopped, in order.
    pub output: Vec<String>,
    /// The edit that would fix it, where the runtime can name one (§6.3).
    pub repair: Option<Repair>,
    /// For a denial by the operator's own grant, the flag that would permit it.
    pub grant: Option<String>,
    /// For a denial by a limit, the limit, as data (`Refused`).
    pub limit: Option<serde_json::Value>,
    /// Whether the run spent its step budget.
    pub step_limit: bool,
    /// For a grant that narrows nothing, the flag it might have been meant as.
    pub narrows_nothing: Option<NarrowsNothing>,
    /// For a flow the clearances refused (M31): what was being sent where, and the
    /// `--clear` flags that would let it go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
}

/// What a run was stopped from sending, and where (M31).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    /// The operation: `Fs.write`, `Net.post`, `Model.complete`.
    pub operation: String,
    /// The labels nothing clears for the place.
    pub labels: Vec<String>,
    /// Where it would have gone, as a `--clear` names it.
    pub place: String,
    /// The flags that would clear it, one `--clear` for each label.
    pub clear: String,
}

/// A grant that narrows something the program does not have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NarrowsNothing {
    /// The flag as it was probably meant, if one can be named.
    pub fix: Option<String>,
}

impl Outcome {
    /// The outcome of a run made in this process.
    #[must_use]
    pub fn of(outcome: &Result<Run, RuntimeError>) -> Self {
        match outcome {
            Ok(run) => Outcome::Finished(Finished {
                shown: run.value.shown(),
                value: serde_json::to_value(&run.value).unwrap_or(serde_json::Value::Null),
                output: run.output.clone(),
                performances: run.performances,
                native: run.native,
                actors: run.actors,
            }),
            Err(err) => Outcome::Failed(Failure::of(err)),
        }
    }
}

impl Failure {
    /// What a runtime error says, as data.
    #[must_use]
    pub fn of(err: &RuntimeError) -> Self {
        let (grant, limit) = match &err.error {
            EvalError::Denied { grant, limit, .. } => (
                grant.clone(),
                limit
                    .as_deref()
                    .map(|limit| serde_json::to_value(limit).unwrap_or(serde_json::Value::Null)),
            ),
            _ => (None, None),
        };
        let narrows_nothing = match &err.error {
            EvalError::NarrowsNothing { fix, .. } => Some(NarrowsNothing { fix: fix.clone() }),
            _ => None,
        };
        let flow = match &err.error {
            EvalError::FlowRefused(refusal) => Some(Flow {
                operation: refusal.operation.clone(),
                labels: refusal.labels.clone(),
                place: refusal.place.clone(),
                clear: refusal.clear_flags(),
            }),
            _ => None,
        };
        Failure {
            code: err.error.code().to_string(),
            message: err.error.to_string(),
            span: err.span,
            output: err.output.clone(),
            repair: err.repair.as_deref().cloned(),
            grant,
            limit,
            step_limit: matches!(err.error, EvalError::StepLimit(_)),
            narrows_nothing,
            flow,
        }
    }
}

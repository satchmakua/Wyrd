//! Functions compiled to native code, which a run calls in place of interpreting them
//! (M20, M20.5, §16.2).
//!
//! The interpreter stays the run. Every effect, every capability operation, and every
//! interaction with the host is its own, so compiled code holds no authority and passes
//! through no broker: it is handed values and gives one back. What it costs the run —
//! depth, steps — is charged to the run's own limits, and the functions it ran are added
//! to what the next interaction says ran (§13.4), so a run's journal is the same
//! whichever way its pure functions ran, and `why` names the same definitions.

use wyrd_syntax::ast::Module;
use wyrd_syntax::Span;

use crate::value::{EvalError, Value};

/// How far one call of compiled code may go: the depth it runs at — the call itself
/// counted, as the interpreter counts it — the run's depth limit, and the steps the run
/// has left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeLimits {
    pub depth: u64,
    pub depth_limit: u64,
    pub steps: u64,
}

/// What a call of compiled code came to.
#[derive(Clone, Debug, PartialEq)]
pub enum NativeOutcome {
    /// The value it gave back.
    Value(Value),
    /// The failure that stopped it, and where: the run's failure, as the interpreter
    /// reports it.
    Failed(EvalError, Span),
    /// Run the call on the interpreter instead: an argument was not what the compiled
    /// code takes, or the compiled code met something only the interpreter reports in
    /// full — an error with its repair. Compiled functions perform no effects, so
    /// running one again changes nothing but the time it takes.
    Interpret,
}

/// One call of compiled code: what it came to, the steps it took, and every function
/// that ran.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeCall {
    pub outcome: NativeOutcome,
    pub steps: u64,
    pub ran: Vec<String>,
}

/// A module's functions, compiled.
pub trait Compiled {
    /// Whether `name` was compiled.
    fn has(&self, name: &str) -> bool;

    /// Call a compiled function with the values the interpreter holds.
    fn call(&self, name: &str, args: &[Value], limits: NativeLimits) -> NativeCall;
}

/// Compile a module's core for a run. Called on the run's own thread, so what it makes
/// never crosses one.
pub type Compile = fn(&Module) -> Result<Box<dyn Compiled>, String>;

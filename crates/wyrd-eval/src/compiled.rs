//! Functions compiled to native code, which a run calls in place of interpreting them
//! (M20, M20.5, M20.6, §16.2).
//!
//! The interpreter stays the run. Every effect, every capability operation, and every
//! interaction with the host is its own, so compiled code holds no authority and passes
//! through no broker: it is handed values and gives one back. What it does not do itself
//! — an effect, an operation on a capability, a call of a function that did not compile,
//! a function literal — it asks the run for: the interpreter evaluates that expression of
//! the module, in the scope compiled code is in, exactly as it would have there. What
//! compiled code costs the run — depth, steps — is charged to the run's own limits, and
//! the functions it ran are added to what the next interaction says ran (§13.4), so a
//! run's journal is the same whichever way its functions ran, and `why` names the same
//! definitions.

use wyrd_syntax::ast::Module;
use wyrd_syntax::Span;

use crate::value::{EvalError, Value};

/// How far one call of compiled code may go: the depth it runs at — the call itself
/// counted, as the interpreter counts it — the run's depth limit, and the steps the run
/// has left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeLimits {
    /// The depth the call runs at, the call itself counted.
    pub depth: u64,
    /// The run's depth limit.
    pub depth_limit: u64,
    /// The steps the run has left.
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
    /// Evaluation left the call from inside an expression compiled code asked the run
    /// for — a failure there, or a handler arm that finished without resuming — and the
    /// run goes on with where it went, as it would have had the call been interpreted.
    Left,
    /// Run the call on the interpreter instead: an argument was not what the compiled
    /// code takes, or the compiled code met something only the interpreter reports in
    /// full — an error with its repair. Running it again changes nothing but the time it
    /// takes: what the compiled code asked the run for is answered, the second time, from
    /// what the run answered the first, so nothing it asked for happens twice (M20.6).
    Interpret,
}

/// One call of compiled code: what it came to, the steps it took since it was called or
/// last asked the run for something, and every function that ran since then.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeCall {
    /// What the call came to.
    pub outcome: NativeOutcome,
    /// The steps it took since it was called or last asked the run for something.
    pub steps: u64,
    /// Every function that ran since then.
    pub ran: Vec<String>,
}

/// An expression of the module that compiled code does not evaluate itself, asked of the
/// run with what the run needs to evaluate it where compiled code is (M20.6).
#[derive(Clone, Debug, PartialEq)]
pub struct Site<'s> {
    /// The expression, by where it is in the source.
    pub at: Span,
    /// Each local in scope there, once, with its value.
    pub scope: Vec<(String, Value)>,
    /// The compiled functions between the run's call and the expression, outermost
    /// first: they are on the call chain an interaction there is made from (§13.4).
    pub calls: Vec<&'s str>,
    /// The compiled functions that ran since compiled code was called or last asked.
    pub ran: Vec<&'s str>,
    /// How deep compiled code is, counted as the interpreter counts.
    pub depth: u64,
    /// The steps compiled code spent since it was called or last asked.
    pub steps: u64,
}

/// What the run answers compiled code.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// What the expression came to, and the steps the run has left.
    Value(Value, u64),
    /// Evaluation left the expression: compiled code unwinds to the run, which goes on
    /// with where evaluation went ([`NativeOutcome::Left`]).
    Left,
    /// There is no run to ask: compiled code hands the call back
    /// ([`NativeOutcome::Interpret`]).
    HandBack,
}

/// What compiled code asks: the run it is part of.
pub trait Back {
    /// Evaluate an expression of the module for compiled code.
    fn interpret(&mut self, site: Site<'_>) -> Answer;
}

/// Compiled code run with no interpreter behind it (`wyrd run --native`): there is no one
/// to ask, so any expression it would ask for hands the call back.
#[derive(Clone, Copy, Debug, Default)]
pub struct Alone;

impl Back for Alone {
    fn interpret(&mut self, _site: Site<'_>) -> Answer {
        Answer::HandBack
    }
}

/// A module's functions, compiled.
pub trait Compiled {
    /// Whether `name` was compiled.
    fn has(&self, name: &str) -> bool;

    /// Whether compiled code asks the run to evaluate the expression at `at`.
    fn asks(&self, at: Span) -> bool;

    /// Call a compiled function with the values the interpreter holds, asking `back` for
    /// what the compiled code does not do itself.
    fn call(
        &self,
        name: &str,
        args: &[Value],
        limits: NativeLimits,
        back: &mut dyn Back,
    ) -> NativeCall;
}

/// Compile a module's core for a run. Called on the run's own thread, so what it makes
/// never crosses one.
pub type Compile = fn(&Module) -> Result<Box<dyn Compiled>, String>;

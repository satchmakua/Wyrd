//! A tree-walking interpreter with **one-shot** algebraic effect handlers (§9.3).
//!
//! The point of this milestone is not speed — native codegen arrives in Phase 2 — it
//! is to make the effect semantics real and observable:
//!
//! - **No ambient authority (§9.4).** The interpreter never reads a global clock or
//!   RNG. `clock.now()` and `random.next_u64()` are *performances* that travel out to
//!   whichever handler is installed; Weft is semantically the outermost handler for
//!   the ones user code does not catch (§9.3).
//! - **Handlers give effects their meaning.** Seeding, mocking, tracing, and the
//!   journal's own record/replay are the same mechanism — swap the handler, keep the
//!   code. `with_seed` in the tests is exactly the design's example.
//! - **Continuations are one-shot.** A handler resumes at most once. `wyrd-check`
//!   enforces that statically (`W0202`/`W0203`), which lets the interpreter implement
//!   resumption without capturing a continuation at all: a tail `resume(v)` *is* "the
//!   performance evaluates to `v`".
//!
//! ## Honest boundaries (M4)
//!
//! - **Handler arms must resume.** Abortive handlers — answering a performance by
//!   discarding the rest of the computation — need unwinding machinery this milestone
//!   does not build. Arms are tail-resumptive, which covers seeding, mocking, and
//!   virtualized clocks; `wyrd-check` rejects the rest rather than mis-running it.
//! - **Values are scalars, strings, and lists.** Structs, enums, and closures need the
//!   type checker that can describe them.
//! - **Evaluation is bounded** by a step limit and a call-depth limit, so a
//!   non-terminating program yields a diagnostic instead of hanging the toolchain.

pub mod broker;
pub mod effects;
pub mod value;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wyrd_syntax::ast::{
    BinOp, Block, Expr, FnBody, HandlerArm, Item, Lit, Module, Stmt, Type, UnOp,
};
use wyrd_syntax::Span;

pub use broker::{Broker, CapId, Denial};
pub use effects::{Operation, SplitMix64};
pub use value::{EvalError, EvalResult, RuntimeError, Value};

/// How a run is configured. Determinism is a *configuration*, recorded once, from
/// which draws are re-derived (§13.2) — not a per-draw recording.
#[derive(Clone, Copy, Debug)]
pub struct RunConfig {
    /// Seed for the default `random` handler.
    pub seed: u64,
    /// The value the default `clock` handler reports, in milliseconds. A fixed
    /// virtual clock keeps a default run reproducible (§13.7 `replay` mode).
    pub clock_start_ms: i64,
    /// Maximum evaluation steps before giving up.
    pub step_limit: u64,
    /// Maximum Wyrd call depth.
    ///
    /// Deliberately conservative: one Wyrd frame costs several native frames
    /// (`call_named` → `eval_block` → `eval` → `eval_call` → …), and a native stack
    /// overflow is a fatal, uncatchable abort — strictly worse than a diagnostic. The
    /// bound is set to survive the smallest stack the toolchain runs on (a 2 MiB test
    /// thread) with margin, and is raisable per run for programs that need it.
    pub depth_limit: usize,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            seed: 0,
            clock_start_ms: 0,
            step_limit: 10_000_000,
            depth_limit: 64,
        }
    }
}

/// What a completed run produced.
#[derive(Clone, Debug)]
pub struct Run {
    /// The entry point's return value.
    pub value: Value,
    /// Lines written by `io.print`, in order.
    pub output: Vec<String>,
    /// The number of effect performances that reached a handler.
    pub performances: u64,
}

/// Run `entry` in `module`.
///
/// # Errors
///
/// Returns a [`RuntimeError`] if the entry point is missing, evaluation fails, or a
/// bound (steps, depth) is exceeded.
pub fn run_module(module: &Module, entry: &str, config: RunConfig) -> Result<Run, RuntimeError> {
    let mut interp = Interpreter::new(module, config);
    let roots = interp.root_grants(entry);
    let value = match interp.call_named(entry, roots, module.span) {
        Ok(value) => value,
        Err(mut failure) => {
            failure.output = interp.output;
            return Err(failure);
        }
    };
    Ok(Run {
        value,
        output: interp.output,
        performances: interp.performances,
    })
}

/// A handler installed by a `handle` expression.
struct HandlerFrame {
    arms: Vec<HandlerArm>,
    /// The environment captured where the handler was installed, so an arm body sees
    /// the bindings lexically around its `handle`.
    env: Vec<HashMap<String, Value>>,
}

struct Interpreter<'a> {
    /// Top-level functions by name.
    fns: HashMap<String, &'a Item>,
    /// Lexical scopes; the last is innermost.
    env: Vec<HashMap<String, Value>>,
    handlers: Vec<HandlerFrame>,
    /// One entry per handler arm currently being evaluated, counting how many times
    /// its `resume` has been used — so a second resumption is caught even if the
    /// static check was bypassed (defence in depth for the one-shot rule).
    resume_stack: Vec<u32>,
    /// Declared capabilities: name -> the operations it authorizes.
    capabilities: BTreeMap<String, BTreeSet<String>>,
    /// Authority lives here, not in the values that reference it (§9.4).
    broker: Broker,
    rng: SplitMix64,
    config: RunConfig,
    output: Vec<String>,
    steps: u64,
    depth: usize,
    performances: u64,
}

impl<'a> Interpreter<'a> {
    fn new(module: &'a Module, config: RunConfig) -> Self {
        let mut fns = HashMap::new();
        for item in &module.items {
            if let Item::Fn { sig, .. } = item {
                fns.insert(sig.name.text.clone(), item);
            }
        }
        let mut capabilities = BTreeMap::new();
        for item in &module.items {
            if let Item::Capability {
                name, operations, ..
            } = item
            {
                capabilities.insert(
                    name.text.clone(),
                    operations.iter().map(|op| op.name.text.clone()).collect(),
                );
            }
        }
        Self {
            fns,
            capabilities,
            broker: Broker::new(),
            env: vec![HashMap::new()],
            handlers: Vec::new(),
            resume_stack: Vec::new(),
            rng: SplitMix64::new(config.seed),
            config,
            output: Vec::new(),
            steps: 0,
            depth: 0,
            performances: 0,
        }
    }

    fn tick(&mut self, span: Span) -> Result<(), RuntimeError> {
        self.steps += 1;
        if self.steps > self.config.step_limit {
            return Err(err(EvalError::StepLimit(self.config.step_limit), span));
        }
        Ok(())
    }

    fn lookup(&self, name: &str) -> Option<Value> {
        self.env.iter().rev().find_map(|s| s.get(name).cloned())
    }

    /// Assign to the innermost scope that already binds `name`, else bind it here.
    fn bind(&mut self, name: &str, value: Value) {
        if let Some(scope) = self.env.last_mut() {
            scope.insert(name.to_string(), value);
        }
    }

    // --- Calls ------------------------------------------------------------------

    fn call_named(&mut self, name: &str, args: Vec<Value>, span: Span) -> EvalResult {
        let Some(item) = self.fns.get(name).copied() else {
            return Err(err(EvalError::Unbound(name.to_string()), span));
        };
        let Item::Fn { sig, body, .. } = item else {
            return Err(err(EvalError::Unbound(name.to_string()), span));
        };
        if sig.params.len() != args.len() {
            return Err(err(
                EvalError::Arity {
                    name: name.to_string(),
                    expected: sig.params.len(),
                    got: args.len(),
                },
                span,
            ));
        }
        let FnBody::Block { block } = body else {
            return Err(err(
                EvalError::Other(format!("`{name}` has no body to run")),
                span,
            ));
        };

        self.depth += 1;
        if self.depth > self.config.depth_limit {
            self.depth -= 1;
            return Err(err(EvalError::StackOverflow(self.config.depth_limit), span));
        }
        // A function body sees its parameters and the globals, never the caller's
        // locals: swap in a fresh environment for the duration of the call.
        let mut frame = HashMap::new();
        for (param, value) in sig.params.iter().zip(args) {
            frame.insert(param.name.text.clone(), value);
        }
        let saved = std::mem::replace(&mut self.env, vec![frame]);
        let result = self.eval_block(block);
        self.env = saved;
        self.depth -= 1;
        result
    }

    /// The entry point receives root grants; everything downstream receives authority
    /// as arguments (§9.4).
    ///
    /// Only the runtime can mint a root capability — there is no surface syntax for
    /// forging one, which is what makes authority unforgeable rather than conventional.
    fn root_grants(&mut self, entry: &str) -> Vec<Value> {
        let Some(Item::Fn { sig, .. }) = self.fns.get(entry).copied() else {
            return Vec::new();
        };
        let params: Vec<_> = sig.params.iter().map(|p| p.ty.clone()).collect();
        params
            .iter()
            .map(|ty| {
                let cap = ty
                    .as_ref()
                    .and_then(|t| capability_name(t, &self.capabilities));
                match cap {
                    Some(name) => {
                        let id = self.broker.root(&name);
                        Value::Capability { name, id }
                    }
                    // A non-capability entry parameter has no value to supply; Unit
                    // keeps the arity right rather than failing the call outright.
                    None => Value::Unit,
                }
            })
            .collect()
    }

    /// Dispatch an operation on a capability value through the broker.
    ///
    /// `narrow` / `metered` / `revoke` are the three governing operations (§9.4);
    /// anything else must be an operation the capability declares, and it is
    /// authorized before it can reach the world.
    fn capability_op(
        &mut self,
        cap_name: &str,
        id: usize,
        op: &str,
        args: &[wyrd_syntax::ast::Arg],
        span: Span,
    ) -> EvalResult {
        match op {
            "narrow" => {
                let mut hosts = Vec::new();
                for arg in args {
                    if let Value::List { items } = self.eval(&arg.value)? {
                        for item in items {
                            hosts.push(item.to_string());
                        }
                    }
                }
                let derived = self.broker.narrow(id, &hosts);
                Ok(Value::Capability {
                    name: cap_name.to_string(),
                    id: derived,
                })
            }
            "metered" => {
                let mut budget = 0u64;
                for arg in args {
                    if let Value::Int { value } = self.eval(&arg.value)? {
                        budget = u64::try_from(value).unwrap_or(0);
                    }
                }
                let derived = self.broker.meter(id, budget);
                Ok(Value::Capability {
                    name: cap_name.to_string(),
                    id: derived,
                })
            }
            "revoke" => {
                self.broker.revoke(id);
                Ok(Value::Unit)
            }
            _ => {
                let declared = self
                    .capabilities
                    .get(cap_name)
                    .is_some_and(|ops| ops.contains(op));
                if !declared {
                    let denial = broker::Denial::UnknownOperation {
                        name: cap_name.to_string(),
                        operation: op.to_string(),
                    };
                    return Err(err(EvalError::Denied(denial.to_string()), span));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(&arg.value)?);
                }
                // The target host, where the operation names one — the point at which
                // an attenuated capability actually bites.
                let host = values.iter().find_map(|v| match v {
                    Value::Str { value } => broker::host_of(value),
                    _ => None,
                });
                if let Err(denial) = self.broker.authorize(id, host.as_deref()) {
                    return Err(err(EvalError::Denied(denial.to_string()), span));
                }
                self.performances += 1;
                // Authorized. A handler may answer the operation (mocking, recording);
                // otherwise this bring-up interpreter reports success without doing
                // real I/O — Weft performs it for real from Phase 1.
                let path = format!("{cap_name}.{op}");
                if self.has_handler(&path) {
                    return self.perform(&path, values, span);
                }
                Ok(Value::Str {
                    value: format!("<{path} ok>"),
                })
            }
        }
    }

    /// Whether any installed handler answers `path`.
    fn has_handler(&self, path: &str) -> bool {
        self.handlers
            .iter()
            .any(|frame| frame.arms.iter().any(|a| a.operation.dotted() == path))
    }

    // --- Effect performance -----------------------------------------------------

    /// Perform an ambient effect operation: find the innermost matching handler, or
    /// fall back to the interpreter's outermost (Weft-role) handler.
    fn perform(&mut self, path: &str, args: Vec<Value>, span: Span) -> EvalResult {
        self.performances += 1;

        // Search installed handlers innermost-first.
        if let Some(index) = self
            .handlers
            .iter()
            .rposition(|frame| frame.arms.iter().any(|a| a.operation.dotted() == path))
        {
            let arm = self.handlers[index]
                .arms
                .iter()
                .find(|a| a.operation.dotted() == path)
                .expect("rposition matched this frame")
                .clone();
            let mut scope: HashMap<String, Value> = HashMap::new();
            for (param, value) in arm.params.iter().zip(args) {
                scope.insert(param.text.clone(), value);
            }

            // The arm body runs in the handler's *defining* environment, and with the
            // handler stack truncated below this frame so a handler does not answer
            // its own performances.
            let mut arm_env = self.handlers[index].env.clone();
            arm_env.push(scope);
            let saved_env = std::mem::replace(&mut self.env, arm_env);
            let deeper = self.handlers.split_off(index);

            // `resume(v)` inside the arm evaluates to `v` — sound precisely because
            // the static check guarantees it is tail-positioned and used once.
            self.resume_stack.push(0);
            let result = self.eval(&arm.body);
            self.resume_stack.pop();

            self.handlers.extend(deeper);
            self.env = saved_env;
            return result;
        }

        self.default_handler(path, &args, span)
    }

    /// Weft's role: the outermost handler for effects nothing else caught (§9.3).
    fn default_handler(&mut self, path: &str, args: &[Value], span: Span) -> EvalResult {
        match path {
            "random.next_u64" => {
                let raw = self.rng.next_u64();
                #[allow(clippy::cast_possible_wrap)]
                Ok(Value::Int {
                    value: (raw >> 1) as i64,
                })
            }
            "random.next_int" => {
                let bound = match args.first() {
                    Some(Value::Int { value }) => *value,
                    _ => 0,
                };
                Ok(Value::Int {
                    value: self.rng.next_int(bound),
                })
            }
            "clock.now" => Ok(Value::Int {
                value: self.config.clock_start_ms,
            }),
            "io.print" => {
                let line = args.first().map_or(String::new(), ToString::to_string);
                self.output.push(line);
                Ok(Value::Unit)
            }
            other => Err(err(EvalError::UnhandledEffect(other.to_string()), span)),
        }
    }

    // --- Statements and blocks --------------------------------------------------

    fn eval_block(&mut self, block: &Block) -> EvalResult {
        self.env.push(HashMap::new());
        let result = self.eval_block_inner(block);
        self.env.pop();
        result
    }

    fn eval_block_inner(&mut self, block: &Block) -> EvalResult {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    let v = self.eval(value)?;
                    self.bind(&name.text, v);
                }
                Stmt::Expr { expr, .. } => {
                    self.eval(expr)?;
                }
            }
        }
        match &block.tail {
            Some(tail) => self.eval(tail),
            None => Ok(Value::Unit),
        }
    }

    // --- Expressions ------------------------------------------------------------

    fn eval(&mut self, expr: &Expr) -> EvalResult {
        self.tick(expr_span(expr))?;
        match expr {
            Expr::Lit { value, span } => Ok(literal(value, *span)),
            Expr::Name { ident, span } => self
                .lookup(&ident.text)
                // A bare name that is not a local may still be a top-level function,
                // which is how a function gets passed as a value.
                .or_else(|| {
                    self.fns.contains_key(&ident.text).then(|| Value::Fn {
                        name: ident.text.clone(),
                    })
                })
                .ok_or_else(|| err(EvalError::Unbound(ident.text.clone()), *span)),
            Expr::Unary { op, expr, span } => {
                let v = self.eval(expr)?;
                Self::eval_unary(*op, v, *span)
            }
            Expr::Binary { op, lhs, rhs, span } => {
                let l = self.eval(lhs)?;
                let r = self.eval(rhs)?;
                Self::eval_binary(*op, &l, &r, *span)
            }
            Expr::List { elems, .. } => {
                let mut items = Vec::with_capacity(elems.len());
                for e in elems {
                    items.push(self.eval(e)?);
                }
                Ok(Value::List { items })
            }
            Expr::Call { callee, args, span } => self.eval_call(callee, args, *span),
            Expr::Handle { body, arms, .. } => {
                self.handlers.push(HandlerFrame {
                    arms: arms.clone(),
                    env: self.env.clone(),
                });
                let result = self.eval(body);
                self.handlers.pop();
                result
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let value = self.eval(scrutinee)?;
                self.eval_match(&value, arms, expr_span(expr))
            }
            // `?` on a non-Result value is the identity until `Result` exists as a
            // runtime value; the type checker is what will give it meaning.
            Expr::Try { expr, .. } => self.eval(expr),
            Expr::Field { base, field, span } => {
                let _ = self.eval(base)?;
                Err(err(
                    EvalError::Other(format!(
                        "field access `.{}` is not supported yet",
                        field.text
                    )),
                    *span,
                ))
            }
            Expr::Error { span } => Err(err(
                EvalError::Other("cannot run a program with parse errors".into()),
                *span,
            )),
        }
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        args: &[wyrd_syntax::ast::Arg],
        span: Span,
    ) -> EvalResult {
        // An ambient effect operation: `random.next_u64()`, `io.print(x)`, …
        if let Some(path) = dotted_callee(callee) {
            if effects::is_operation(&path) {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(&arg.value)?);
                }
                return self.perform(&path, values, span);
            }
        }

        // An operation on a capability value goes through the broker.
        if let Expr::Field { base, field, .. } = callee {
            let receiver = self.eval(base)?;
            if let Value::Capability { name, id } = receiver {
                return self.capability_op(&name, id, &field.text, args, span);
            }
            return Err(err(
                EvalError::Other(format!(
                    "`.{}` is not supported on {}",
                    field.text,
                    receiver.type_name()
                )),
                span,
            ));
        }

        if let Expr::Name { ident, .. } = callee {
            // `resume(v)` — answer the suspended performance with `v`.
            if ident.text == "resume" {
                let Some(uses) = self.resume_stack.last().copied() else {
                    return Err(err(
                        EvalError::Other("`resume` is only valid inside a handler arm".into()),
                        span,
                    ));
                };
                if uses > 0 {
                    return Err(err(EvalError::ContinuationReused, span));
                }
                if let Some(slot) = self.resume_stack.last_mut() {
                    *slot += 1;
                }
                return match args.first() {
                    Some(arg) => self.eval(&arg.value),
                    None => Ok(Value::Unit),
                };
            }
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(self.eval(&arg.value)?);
            }
            // A local holding a function reference is called through it.
            let target = match self.lookup(&ident.text) {
                Some(Value::Fn { name }) => name,
                _ => ident.text.clone(),
            };
            return self.call_named(&target, values, span);
        }

        Err(err(
            EvalError::Other("only direct calls and effect operations are supported".into()),
            span,
        ))
    }

    fn eval_match(
        &mut self,
        value: &Value,
        arms: &[wyrd_syntax::ast::Arm],
        span: Span,
    ) -> EvalResult {
        use wyrd_syntax::ast::Pattern;
        for arm in arms {
            match &arm.pattern {
                Pattern::Wildcard { .. } => return self.eval(&arm.body),
                Pattern::Lit { value: lit, span } => {
                    if literal(lit, *span) == *value {
                        return self.eval(&arm.body);
                    }
                }
                // A bare identifier binds (nullary-variant resolution needs names).
                Pattern::Ident { ident, .. } => {
                    self.env.push(HashMap::new());
                    self.bind(&ident.text, value.clone());
                    let result = self.eval(&arm.body);
                    self.env.pop();
                    return result;
                }
                Pattern::Ctor { .. } => {}
            }
        }
        Err(err(EvalError::NoMatchingArm, span))
    }

    fn eval_unary(op: UnOp, v: Value, span: Span) -> EvalResult {
        match (op, &v) {
            (UnOp::Neg, Value::Int { value }) => Ok(Value::Int { value: -value }),
            (UnOp::Neg, Value::Float { value }) => Ok(Value::Float { value: -value }),
            (UnOp::Not, Value::Bool { value }) => Ok(Value::Bool { value: !value }),
            // References are transparent in the interpreter: there is no separate
            // runtime representation for a borrow.
            (UnOp::Ref | UnOp::RefMut, _) => Ok(v),
            _ => Err(err(
                EvalError::Other(format!("cannot apply this operator to {}", v.type_name())),
                span,
            )),
        }
    }

    fn eval_binary(op: BinOp, l: &Value, r: &Value, span: Span) -> EvalResult {
        use BinOp::{Add, Concat, Div, Eq, Ge, Gt, Le, Lt, Mul, Ne, Rem, Sub};
        let bad = || {
            err(
                EvalError::BadOperands {
                    op: op.symbol().to_string(),
                    lhs: l.type_name(),
                    rhs: r.type_name(),
                },
                span,
            )
        };
        match op {
            Eq => Ok(Value::Bool { value: l == r }),
            Ne => Ok(Value::Bool { value: l != r }),
            // `++` renders both sides, so `"n = " ++ 1` works without a cast.
            Concat => Ok(Value::Str {
                value: format!("{l}{r}"),
            }),
            Lt | Gt | Le | Ge => {
                let ord = match (l, r) {
                    (Value::Int { value: a }, Value::Int { value: b }) => a.partial_cmp(b),
                    (Value::Float { value: a }, Value::Float { value: b }) => a.partial_cmp(b),
                    (Value::Str { value: a }, Value::Str { value: b }) => a.partial_cmp(b),
                    _ => return Err(bad()),
                };
                let Some(ord) = ord else {
                    return Ok(Value::Bool { value: false }); // NaN compares false
                };
                Ok(Value::Bool {
                    value: match op {
                        Lt => ord.is_lt(),
                        Gt => ord.is_gt(),
                        Le => ord.is_le(),
                        _ => ord.is_ge(),
                    },
                })
            }
            Add | Sub | Mul | Div | Rem => match (l, r) {
                (Value::Int { value: a }, Value::Int { value: b }) => {
                    let value = match op {
                        Add => a.wrapping_add(*b),
                        Sub => a.wrapping_sub(*b),
                        Mul => a.wrapping_mul(*b),
                        Div | Rem if *b == 0 => {
                            return Err(err(EvalError::Other("division by zero".into()), span))
                        }
                        Div => a.wrapping_div(*b),
                        _ => a.wrapping_rem(*b),
                    };
                    Ok(Value::Int { value })
                }
                (Value::Float { value: a }, Value::Float { value: b }) => {
                    let value = match op {
                        Add => a + b,
                        Sub => a - b,
                        Mul => a * b,
                        Div => a / b,
                        _ => a % b,
                    };
                    Ok(Value::Float { value })
                }
                _ => Err(bad()),
            },
        }
    }
}

/// The dotted path of a call's callee when it is a chain of field accesses over a
/// name (`random.next_u64`), else `None`.
fn dotted_callee(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Name { ident, .. } => Some(ident.text.clone()),
        Expr::Field { base, field, .. } => {
            let base = dotted_callee(base)?;
            Some(format!("{base}.{}", field.text))
        }
        _ => None,
    }
}

fn literal(lit: &Lit, _span: Span) -> Value {
    match lit {
        Lit::Int { text } => Value::Int {
            value: text.replace('_', "").parse().unwrap_or(0),
        },
        Lit::Float { text } => Value::Float {
            value: text.replace('_', "").parse().unwrap_or(0.0),
        },
        Lit::Str { value } => Value::Str {
            value: value.clone(),
        },
        Lit::Bool { value } => Value::Bool { value: *value },
    }
}

/// Attach a span to an evaluation error.
fn err(error: EvalError, span: Span) -> RuntimeError {
    RuntimeError::new(error, span)
}

/// The capability a type names, looking through `&` / `&mut`.
fn capability_name(ty: &Type, caps: &BTreeMap<String, BTreeSet<String>>) -> Option<String> {
    match ty {
        Type::Named { path, .. } => {
            let name = path.dotted();
            caps.contains_key(&name).then_some(name)
        }
        Type::Ref { inner, .. } => capability_name(inner, caps),
    }
}

fn expr_span(expr: &Expr) -> Span {
    match expr {
        Expr::Lit { span, .. }
        | Expr::Name { span, .. }
        | Expr::Field { span, .. }
        | Expr::Call { span, .. }
        | Expr::Unary { span, .. }
        | Expr::Binary { span, .. }
        | Expr::Try { span, .. }
        | Expr::List { span, .. }
        | Expr::Match { span, .. }
        | Expr::Handle { span, .. }
        | Expr::Error { span } => *span,
    }
}

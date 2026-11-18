//! A tree-walking interpreter with **one-shot** algebraic effect handlers (§9.3).
//!
//! The point is not speed — native codegen arrives in Phase 2 — it is to make the
//! language's semantics real and observable:
//!
//! - **No ambient authority (§9.4).** The interpreter never reads a global clock or
//!   RNG. `clock.now()` and `random.next_u64()` are *performances* that travel out to
//!   whichever handler is installed; Weft is semantically the outermost handler for
//!   the ones user code does not catch (§9.3).
//! - **Handlers give effects their meaning.** Seeding, mocking, tracing, and the
//!   journal's own record/replay are the same mechanism — swap the handler, keep the
//!   code.
//! - **Continuations are one-shot.** An arm either resumes the performance once —
//!   `resume(v)` in tail position, which `wyrd-check` enforces (`W0202`/`W0203`) — or
//!   finishes without resuming, which **aborts** the handled computation: the `handle`
//!   expression evaluates to the arm's value. Neither needs a captured continuation,
//!   which is why a tree-walker can implement both exactly.
//! - **Values have value semantics** with copy-on-write sharing (see [`value`]).
//! - **Integer arithmetic is checked**: overflow and division by zero are errors.
//! - **Evaluation is bounded** by a step limit and a call-depth limit, and runs on a
//!   dedicated thread whose stack is sized for that depth, so deep recursion works and
//!   runaway recursion yields a diagnostic instead of crashing the toolchain.

pub mod broker;
pub mod effects;
pub mod grants;
pub mod host;
mod ops;
mod repair;
mod stdlib;
mod toolchain;
pub mod url;
pub mod value;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use wyrd_store::ContentHash;
pub use wyrd_store::{Principal, PrincipalError, PrincipalRecord};

use crate::broker::{Access, Limit, Root};
use crate::url::Url;
use wyrd_check::prelude;
use wyrd_syntax::ast::{
    Arg, Arm, AssignOp, BinOp, Block, Expr, FieldInit, FnBody, FnSig, HandlerArm, Ident, Item,
    Module, Param, Stmt, Type,
};
use wyrd_syntax::Span;

pub use broker::{Broker, CapId, Denial};
pub use effects::{Operation, SplitMix64};
pub use grants::{ungranted, FsGrant, Grants, NetGrant, Ungranted};
pub use host::{Host, HttpRequest, HttpResponse, NoWorld, Provenance};
pub use value::{EvalError, EvalResult, Key, RuntimeError, Value};

/// The default budget of evaluation steps for a run.
pub const DEFAULT_STEP_LIMIT: u64 = 10_000_000;

/// The longest one `clock.sleep` may wait: ten minutes. A longer wait is a loop of
/// them, each one journaled.
const MAX_SLEEP_MS: i64 = 600_000;

/// How a run is configured. Determinism is a *configuration*, recorded once, from
/// which draws are re-derived (§13.2) — not a per-draw recording.
#[derive(Clone, Debug)]
pub struct RunConfig {
    /// Seed for the default `random` handler.
    pub seed: u64,
    /// The value the default `clock` handler reports, in milliseconds. A fixed
    /// virtual clock keeps a default run reproducible (§13.7 `replay` mode).
    pub clock_start_ms: i64,
    /// Maximum evaluation steps before giving up.
    pub step_limit: u64,
    /// Maximum Wyrd call depth. The interpreter thread's stack is sized from this, so
    /// raising it is safe: a tree-walker recurses natively, and a native stack
    /// overflow would be a fatal abort rather than a diagnostic.
    pub depth_limit: usize,
    /// The interpreter thread's stack size, overriding the size derived from
    /// `depth_limit` — for hosts with tight memory limits. Whatever the size, running
    /// out stops evaluation with a diagnostic, never a crash.
    pub stack_bytes: Option<usize>,
    /// The ambient effects the run may perform: the entry point's effect row, as the
    /// checker reports it. A performance outside it reaching the runtime stops the run,
    /// so the row an auditor reads bounds what the run did even if inference ever
    /// missed a path. `None` leaves ambient effects unbounded — each one is still
    /// virtual (§13.8) — for a host running code it checks some other way.
    pub effect_bound: Option<BTreeSet<String>>,
    /// What the operator granted the run (§9.4): nothing, unless they say otherwise.
    pub grants: Grants,
    /// The environment the program sees: each variable the operator named, with the
    /// value they gave it, or `None` to pass the host's real value through. A
    /// variable not named here does not exist for the program (§13.8).
    pub env: BTreeMap<String, Option<String>>,
    /// Whether `clock.now()` reads the host's real clock, and `clock.sleep(ms)` really
    /// waits, rather than the run keeping its own clock from `clock_start_ms`.
    pub real_clock: bool,
    /// Who the run acts as (§9.5): [`OPERATOR`] unless the operator names a principal.
    /// An entry-point parameter of type `Principal` receives it.
    pub principal: Principal,
}

/// The principal a run acts as when its operator names none: the person who ran it,
/// unnamed.
pub const OPERATOR: &str = "human:operator";

/// The principal [`OPERATOR`] names.
///
/// # Panics
///
/// Never: [`OPERATOR`] is a well-formed principal, which a test holds it to.
#[must_use]
pub fn operator() -> Principal {
    Principal::parse(OPERATOR).expect("`human:operator` is a valid principal")
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            seed: 0,
            clock_start_ms: 0,
            step_limit: DEFAULT_STEP_LIMIT,
            depth_limit: 20_000,
            stack_bytes: None,
            effect_bound: None,
            grants: Grants::default(),
            env: BTreeMap::new(),
            real_clock: false,
            principal: operator(),
        }
    }
}

/// Native stack reserved per permitted Wyrd call. One Wyrd call is several native
/// frames (`call_named` → `eval_block` → `eval` → `eval_call` → …): about 4–7 KiB in
/// the optimized interpreter, measured, so this is roughly twice the worst case seen.
/// The guard in [`Interpreter::tick`] covers shapes that need more.
const STACK_PER_CALL: usize = 16 * 1024;
/// The derived stack size stays within these bounds, whatever the depth limit. It is
/// reserved address space; pages are committed only as deep recursion touches them.
const MIN_STACK: usize = 64 * 1024 * 1024;
const MAX_STACK: usize = 2 * 1024 * 1024 * 1024;
/// Stack kept free below the guard: room for the frames between two guard checks and
/// for the thread's own start-up frames.
const STACK_MARGIN: usize = 4 * 1024 * 1024;

/// An address on the current native stack. Only compared, never dereferenced.
fn stack_position() -> usize {
    let marker = 0u8;
    std::ptr::addr_of!(marker).addr()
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

/// Run `entry` in `module` with no world behind it: the program can compute, print,
/// and draw seeded random numbers, and every attempt to reach further fails.
///
/// # Errors
///
/// Returns a [`RuntimeError`] if the entry point is missing, evaluation fails, or a
/// bound (steps, depth) is exceeded.
pub fn run_module(module: &Module, entry: &str, config: RunConfig) -> Result<Run, RuntimeError> {
    run_in_world(module, entry, config, &mut NoWorld)
}

/// Run `entry` in `module`, reaching the world through `host` — and only as far as
/// `config.grants` allows: the entry point's capabilities are minted from the grants,
/// and the broker checks every operation on them before the host is asked (§9.4).
///
/// # Errors
///
/// Returns a [`RuntimeError`] if the entry point is missing or asks for a capability
/// that was not granted, evaluation fails, an operation is denied, or a bound (steps,
/// depth) is exceeded.
pub fn run_in_world(
    module: &Module,
    entry: &str,
    config: RunConfig,
    host: &mut (dyn Host + Send),
) -> Result<Run, RuntimeError> {
    // A grant context is surface syntax: what runs is the explicit passing it stands
    // for (§9.4), the same tree `wyrd elaborate` prints.
    let elaborated;
    let module = if wyrd_check::grants::has_grants(module) {
        elaborated = wyrd_check::grants::elaborate(module).0;
        &elaborated
    } else {
        module
    };
    let stack = config.stack_bytes.unwrap_or_else(|| {
        config
            .depth_limit
            .saturating_mul(STACK_PER_CALL)
            .clamp(MIN_STACK, MAX_STACK)
    });
    let internal = |message: String| RuntimeError::new(EvalError::Other(message), module.span);
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("wyrd-eval".into())
            .stack_size(stack)
            .spawn_scoped(scope, move || run_here(module, entry, config, stack, host))
            .map_err(|e| internal(format!("could not start the interpreter thread: {e}")))?;
        handle
            .join()
            .unwrap_or_else(|_| Err(internal("the interpreter panicked".to_string())))
    })
}

/// The body of [`run_in_world`], on whatever thread calls it.
fn run_here(
    module: &Module,
    entry: &str,
    config: RunConfig,
    stack: usize,
    host: &mut (dyn Host + Send),
) -> Result<Run, RuntimeError> {
    let mut interp = Interpreter::new(module, config, host);
    interp.stack_budget = stack.saturating_sub(STACK_MARGIN);
    let outcome = interp
        .root_grants(entry)
        .and_then(|roots| interp.call_named(entry, roots, module.span));
    interp.tell_end();
    let mut failure = match outcome {
        Ok(value) => {
            return Ok(Run {
                value,
                output: interp.output,
                performances: interp.performances,
            })
        }
        Err(Flow::Fail(failure)) => failure,
        Err(Flow::Return(_) | Flow::Break | Flow::Continue | Flow::Abort { .. }) => {
            RuntimeError::new(
                EvalError::Other("control flow escaped the entry point".into()),
                module.span,
            )
        }
    };
    failure.output = interp.output;
    Err(failure)
}

/// Why evaluation stopped before producing a value. Everything but `Fail` is ordinary
/// control flow, caught by the construct it belongs to.
#[derive(Debug)]
enum Flow {
    /// A runtime failure; propagates to the top.
    Fail(RuntimeError),
    /// `return v` (or `?` on an `Err` / `None`), caught by the enclosing call.
    Return(Value),
    /// `break` / `continue`, caught by the innermost loop.
    Break,
    Continue,
    /// A handler arm finished without resuming: unwind to the `handle` that installed
    /// it, which then evaluates to `value`.
    Abort {
        handler: u64,
        value: Value,
    },
}

impl From<RuntimeError> for Flow {
    fn from(error: RuntimeError) -> Self {
        Flow::Fail(error)
    }
}

type Flowing = Result<Value, Flow>;

fn fail(error: EvalError, span: Span) -> Flow {
    Flow::Fail(RuntimeError::new(error, span))
}

fn other(message: impl Into<String>, span: Span) -> Flow {
    fail(EvalError::Other(message.into()), span)
}

/// A handler installed by a `handle` expression.
struct HandlerFrame<'a> {
    /// Distinguishes this installation from every other, so an aborting arm unwinds to
    /// exactly the `handle` that installed it.
    id: u64,
    arms: &'a [HandlerArm],
    /// The environment where the handler was installed, so an arm body sees the
    /// bindings lexically around its `handle`.
    env: Vec<Scope>,
}

type Scope = HashMap<String, Value>;

struct Interpreter<'a> {
    fns: HashMap<&'a str, (&'a FnSig, &'a FnBody)>,
    /// Declared enums: name → (variant, payload arity).
    enums: HashMap<&'a str, Vec<(&'a str, usize)>>,
    /// Declared structs: name → field names, in declaration order.
    structs: HashMap<&'a str, Vec<&'a str>>,
    /// Declared capabilities: name → the operations it authorizes.
    capabilities: BTreeMap<String, BTreeSet<String>>,
    /// Every name the module defines. One that is also a prelude name means the
    /// module's definition there, not the prelude's.
    defined: BTreeSet<&'a str>,
    /// The world, reached only through the broker.
    host: &'a mut (dyn Host + Send),
    /// Lexical scopes; the last is innermost.
    env: Vec<Scope>,
    /// The function literals made so far this run — parameters and body — indexed by
    /// a closure value's `def`, and keyed by source span so each literal has one entry.
    closure_defs: Vec<(&'a [Param], &'a Block)>,
    closure_ids: HashMap<(u32, u32), usize>,
    /// For each function literal, the definition it is written in, and how a call to it
    /// is named in a call chain: its code is that definition's (§6.2).
    closure_owners: Vec<(Arc<str>, Arc<str>)>,
    /// The calls that led to where evaluation is, outermost first (§13.4).
    calls: Vec<Arc<str>>,
    /// The definitions that ran since the last operation the host was told of.
    ran: BTreeSet<Arc<str>>,
    handlers: Vec<HandlerFrame<'a>>,
    next_handler: u64,
    /// One entry per handler arm being evaluated, counting its `resume`s — so a second
    /// resumption is caught even if the static check was bypassed (defence in depth
    /// for the one-shot rule). Cleared across a call: a callee cannot resume its
    /// caller's continuation.
    resume_stack: Vec<u32>,
    /// Authority lives here, not in the values that reference it (§9.4).
    broker: Broker,
    /// Who is acting: the run's principal at the bottom, each enclosing `as` block's
    /// above it, the innermost on top (§9.5).
    acting: Vec<Principal>,
    /// The principals revoked during this run, by id. A principal derived from any of
    /// them is revoked with it.
    revoked: HashSet<ContentHash>,
    rng: SplitMix64,
    config: RunConfig,
    output: Vec<String>,
    steps: u64,
    depth: usize,
    performances: u64,
    /// How long the run has slept on its own clock: there, `clock.now()` is
    /// `clock_start_ms` plus this.
    slept_ms: i64,
    /// Where the interpreter thread's stack began, and how much of it evaluation may
    /// use before it stops with a diagnostic instead of overflowing.
    stack_base: usize,
    stack_budget: usize,
}

impl<'a> Interpreter<'a> {
    fn new(module: &'a Module, config: RunConfig, host: &'a mut (dyn Host + Send)) -> Self {
        let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
        let mut fns = HashMap::new();
        let mut enums = HashMap::new();
        let mut structs = HashMap::new();
        let mut capabilities = BTreeMap::new();
        for item in &module.items {
            match item {
                Item::Fn { sig, body, .. } => {
                    fns.insert(sig.name.text.as_str(), (sig, body));
                }
                Item::Enum { name, variants, .. } => {
                    let variants = variants
                        .iter()
                        .map(|v| (v.name.text.as_str(), v.payload.len()))
                        .collect();
                    enums.insert(name.text.as_str(), variants);
                }
                Item::Struct { name, fields, .. } => {
                    let fields = fields.iter().map(|f| f.name.text.as_str()).collect();
                    structs.insert(name.text.as_str(), fields);
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    capabilities.insert(
                        name.text.clone(),
                        operations.iter().map(|op| op.name.text.clone()).collect(),
                    );
                }
                Item::Use { .. } | Item::Trait { .. } => {}
            }
        }
        for record in prelude::RECORDS {
            if !defined.contains(record.name) {
                let fields = record.fields.iter().map(|(field, _)| *field).collect();
                structs.insert(record.name, fields);
            }
        }
        Self {
            fns,
            enums,
            structs,
            capabilities,
            defined,
            host,
            env: vec![Scope::new()],
            closure_defs: Vec::new(),
            closure_ids: HashMap::new(),
            closure_owners: Vec::new(),
            calls: Vec::new(),
            ran: BTreeSet::new(),
            handlers: Vec::new(),
            next_handler: 0,
            resume_stack: Vec::new(),
            broker: Broker::new(),
            acting: vec![config.principal.clone()],
            revoked: HashSet::new(),
            rng: SplitMix64::new(config.seed),
            config,
            output: Vec::new(),
            steps: 0,
            depth: 0,
            performances: 0,
            slept_ms: 0,
            stack_base: stack_position(),
            stack_budget: usize::MAX,
        }
    }

    /// Charge one evaluation step, and stop cleanly if the step limit is spent or the
    /// native stack is nearly exhausted. A tree-walker recurses natively, so without
    /// the second check a deep enough program would abort the whole process.
    fn tick(&mut self, span: Span) -> Result<(), Flow> {
        self.steps += 1;
        if self.steps > self.config.step_limit {
            return Err(fail(EvalError::StepLimit(self.config.step_limit), span));
        }
        if self.stack_base.abs_diff(stack_position()) > self.stack_budget {
            return Err(fail(EvalError::StackExhausted(self.depth), span));
        }
        Ok(())
    }

    // --- Environment ------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&Value> {
        self.env.iter().rev().find_map(|scope| scope.get(name))
    }

    fn lookup_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.env
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
    }

    fn bind(&mut self, name: &str, value: Value) {
        if let Some(scope) = self.env.last_mut() {
            scope.insert(name.to_string(), value);
        }
    }

    /// The declared enum a bare name refers to, unless a local shadows it.
    fn enum_named(&self, expr: &Expr) -> Option<&'a str> {
        let Expr::Name { ident, .. } = expr else {
            return None;
        };
        if self.lookup(&ident.text).is_some() {
            return None;
        }
        self.enums
            .get_key_value(ident.text.as_str())
            .map(|(name, _)| *name)
    }

    // --- Calls ------------------------------------------------------------------

    fn call_named(&mut self, name: &str, args: Vec<Value>, span: Span) -> Flowing {
        let Some(&(sig, body)) = self.fns.get(name) else {
            return Err(fail(EvalError::Unbound(name.to_string()), span));
        };
        if sig.params.len() != args.len() {
            return Err(fail(
                EvalError::Arity {
                    name: name.to_string(),
                    expected: sig.params.len(),
                    got: args.len(),
                },
                span,
            ));
        }
        let FnBody::Block { block } = body else {
            return Err(other(
                format!("`{name}` is a hole (`= ???`) with no body to run"),
                span,
            ));
        };

        self.depth += 1;
        if self.depth > self.config.depth_limit {
            self.depth -= 1;
            return Err(fail(
                EvalError::StackOverflow(self.config.depth_limit),
                span,
            ));
        }
        // A function body sees its parameters and the globals, never the caller's
        // locals: swap in a fresh environment for the duration of the call.
        let frame: Scope = sig
            .params
            .iter()
            .map(|p| p.name.text.clone())
            .zip(args)
            .collect();
        let name: Arc<str> = Arc::from(name);
        self.ran.insert(Arc::clone(&name));
        self.calls.push(name);
        let saved_env = std::mem::replace(&mut self.env, vec![frame]);
        let saved_resumes = std::mem::take(&mut self.resume_stack);
        let result = self.eval_block(block);
        self.resume_stack = saved_resumes;
        self.env = saved_env;
        self.calls.pop();
        self.depth -= 1;
        match result {
            Ok(value) | Err(Flow::Return(value)) => Ok(value),
            Err(Flow::Break | Flow::Continue) => Err(other(
                "`break` / `continue` escaped the function it appears in",
                span,
            )),
            Err(flow) => Err(flow),
        }
    }

    /// Make a function literal's value: which literal it is, and a snapshot of every
    /// local visible here — the values it closes over (§9.2). Later writes to those
    /// locals are not seen by it, and it cannot write to them.
    fn make_closure(&mut self, params: &'a [Param], body: &'a Block, span: Span) -> Value {
        let def = if let Some(&def) = self.closure_ids.get(&(span.start, span.end)) {
            def
        } else {
            // Its code is part of the definition it is written in.
            let owner = self.calls.last().cloned().unwrap_or_else(|| Arc::from("?"));
            let label: Arc<str> = Arc::from(format!("fn(…) in {owner}"));
            self.closure_defs.push((params, body));
            self.closure_owners.push((owner, label));
            let def = self.closure_defs.len() - 1;
            self.closure_ids.insert((span.start, span.end), def);
            def
        };
        // Inner scopes shadow outer ones; a sorted snapshot keeps equality and display
        // independent of hash order.
        let mut visible: BTreeMap<String, Value> = BTreeMap::new();
        for scope in &self.env {
            for (name, value) in scope {
                visible.insert(name.clone(), value.clone());
            }
        }
        Value::Closure {
            def,
            captured: Arc::new(visible.into_iter().collect()),
        }
    }

    /// Call a function literal: its body sees what it captured and its parameters,
    /// never the caller's locals — the same isolation a named function has.
    fn call_closure(
        &mut self,
        def: usize,
        captured: &[(String, Value)],
        args: Vec<Value>,
        span: Span,
    ) -> Flowing {
        let Some(&(params, body)) = self.closure_defs.get(def) else {
            return Err(other("a function value outlived its run", span));
        };
        if params.len() != args.len() {
            return Err(fail(
                EvalError::Arity {
                    name: "fn(…)".to_string(),
                    expected: params.len(),
                    got: args.len(),
                },
                span,
            ));
        }
        self.depth += 1;
        if self.depth > self.config.depth_limit {
            self.depth -= 1;
            return Err(fail(
                EvalError::StackOverflow(self.config.depth_limit),
                span,
            ));
        }
        let closed_over: Scope = captured.iter().cloned().collect();
        let frame: Scope = params
            .iter()
            .map(|p| p.name.text.clone())
            .zip(args)
            .collect();
        if let Some((owner, label)) = self.closure_owners.get(def).cloned() {
            self.ran.insert(owner);
            self.calls.push(label);
        }
        let saved_env = std::mem::replace(&mut self.env, vec![closed_over, frame]);
        let saved_resumes = std::mem::take(&mut self.resume_stack);
        let result = self.eval_block(body);
        self.resume_stack = saved_resumes;
        self.env = saved_env;
        if self.closure_owners.get(def).is_some() {
            self.calls.pop();
        }
        self.depth -= 1;
        match result {
            Ok(value) | Err(Flow::Return(value)) => Ok(value),
            Err(Flow::Break | Flow::Continue) => Err(other(
                "`break` / `continue` escaped the function literal it appears in",
                span,
            )),
            Err(flow) => Err(flow),
        }
    }

    fn call_value(&mut self, callee: &Value, args: Vec<Value>, span: Span) -> Flowing {
        match callee {
            Value::Fn { name } => {
                let name = name.clone();
                self.call_named(&name, args, span)
            }
            Value::Closure { def, captured } => {
                let captured = Arc::clone(captured);
                self.call_closure(*def, &captured, args, span)
            }
            other_value => Err(other(
                format!("a {} is not callable", other_value.type_name()),
                span,
            )),
        }
    }

    fn eval_args(&mut self, args: &'a [Arg]) -> Result<Vec<Value>, Flow> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(&arg.value)?);
        }
        Ok(values)
    }

    /// The prelude capability `name` refers to here, unless the module defines
    /// something else by that name.
    fn prelude_capability(&self, name: &str) -> Option<&'static prelude::Capability> {
        if self.defined.contains(name) {
            None
        } else {
            prelude::capability(name)
        }
    }

    /// Mint the capability the operator's grants supply, or `None` if they supply
    /// none of its kind.
    fn granted(
        &mut self,
        capability: &'static prelude::Capability,
        span: Span,
    ) -> Result<Option<Value>, Flow> {
        let limit = if capability.name == "Net" {
            match self.config.grants.net.clone() {
                None => return Ok(None),
                Some(NetGrant::Any) => None,
                Some(NetGrant::Hosts(hosts)) => Some(Limit::Hosts(hosts)),
            }
        } else {
            if self.config.grants.fs.is_empty() {
                return Ok(None);
            }
            let mut roots = Vec::new();
            for grant in self.config.grants.fs.clone() {
                let kind = match (grant.read, grant.write) {
                    (true, true) => "fs",
                    (true, false) => "fs.read",
                    _ => "fs.write",
                };
                self.tell("grant", &format!("{kind}={}", grant.path), None, span)?;
                let resolved = self.host.fs_resolve(&grant.path);
                self.halt_check(span)?;
                let real = resolved.map_err(|why| {
                    other(
                        format!("the granted path `{}` cannot be used: {why}", grant.path),
                        span,
                    )
                })?;
                roots.push(Root {
                    lexical: self.host.fs_locate(&grant.path),
                    real,
                    written: grant.path,
                    read: grant.read,
                    write: grant.write,
                });
            }
            Some(Limit::Roots(roots))
        };
        Ok(Some(Value::Capability {
            name: capability.name.to_string(),
            id: self.broker.grant(capability.name, limit),
        }))
    }

    /// A capability of this kind that reaches nothing: what an ungranted field of
    /// `RootCaps` holds. Using it is denied, with the grant that was not given.
    fn withheld(&mut self, capability: &'static prelude::Capability) -> Value {
        let nothing = if capability.name == "Net" {
            Limit::Hosts(BTreeSet::new())
        } else {
            Limit::Roots(Vec::new())
        };
        Value::Capability {
            name: capability.name.to_string(),
            id: self.broker.grant(capability.name, Some(nothing)),
        }
    }

    /// The entry point's arguments: the authority this run was given (§9.4).
    ///
    /// Only the runtime can mint a capability — there is no surface syntax for forging
    /// one, which is what makes authority unforgeable rather than conventional — and
    /// it mints only what the operator granted. A parameter of a prelude capability's
    /// type with no grant behind it stops the run before it starts: default deny. A
    /// capability the module itself declares needs no grant, because it reaches the
    /// world only through a handler, which needs real capabilities of its own.
    fn root_grants(&mut self, entry: &str) -> Result<Vec<Value>, Flow> {
        let Some(&(sig, _)) = self.fns.get(entry) else {
            return Ok(Vec::new());
        };
        let mut values = Vec::with_capacity(sig.params.len());
        for param in &sig.params {
            let type_name = param.ty.as_ref().map(type_name);
            let value = match type_name.as_deref() {
                Some(name) if self.capabilities.contains_key(name) => Value::Capability {
                    name: name.to_string(),
                    id: self.broker.root(name),
                },
                Some("RootCaps") if !self.defined.contains("RootCaps") => {
                    let mut fields = Vec::new();
                    for capability in prelude::CAPABILITIES {
                        let value = match self.granted(capability, param.span)? {
                            Some(value) => value,
                            None => self.withheld(capability),
                        };
                        fields.push((Arc::from(capability.grant), value));
                    }
                    Value::Record {
                        name: "RootCaps".into(),
                        fields: Arc::new(fields),
                    }
                }
                // Who the run acts as: minted by the runtime, from what the operator said,
                // like a capability — a program cannot write one (§9.5).
                Some("Principal") if !self.defined.contains("Principal") => Value::Principal {
                    principal: self.config.principal.clone(),
                },
                Some(name) => match self.prelude_capability(name) {
                    Some(capability) => match self.granted(capability, param.span)? {
                        Some(value) => value,
                        None => {
                            return Err(fail(
                                EvalError::Ungranted {
                                    capability: capability.name.to_string(),
                                    parameter: param.name.text.clone(),
                                    grant: capability.grant.to_string(),
                                },
                                param.span,
                            ))
                        }
                    },
                    // Not a capability: there is no value to supply, and Unit keeps
                    // the arity right rather than failing the call outright.
                    None => Value::Unit,
                },
                None => Value::Unit,
            };
            values.push(value);
        }
        Ok(values)
    }

    fn eval_call(&mut self, callee: &'a Expr, args: &'a [Arg], span: Span) -> Flowing {
        match callee {
            Expr::Name { ident, .. } => self.call_by_name(&ident.text, args, span),
            Expr::Field { base, field, .. } => self.call_dotted(callee, base, field, args, span),
            _ => {
                let target = self.eval(callee)?;
                let values = self.eval_args(args)?;
                self.call_value(&target, values, span)
            }
        }
    }

    fn call_by_name(&mut self, name: &str, args: &'a [Arg], span: Span) -> Flowing {
        if self.lookup(name).is_none() {
            match name {
                "resume" => return self.resume(args, span),
                "Ok" | "Err" | "Some" => {
                    let mut values = self.eval_args(args)?;
                    if values.len() != 1 {
                        return Err(fail(
                            EvalError::Arity {
                                name: name.to_string(),
                                expected: 1,
                                got: values.len(),
                            },
                            span,
                        ));
                    }
                    let value = values.remove(0);
                    return Ok(match name {
                        "Ok" => Value::ok(value),
                        "Err" => Value::err(value),
                        _ => Value::some(value),
                    });
                }
                _ => {}
            }
        }
        let values = self.eval_args(args)?;
        match self.lookup(name).cloned() {
            Some(target) => self.call_value(&target, values, span),
            // A module's own function of the same name wins over the prelude's.
            None if !self.fns.contains_key(name) && prelude::function(name).is_some() => {
                Self::call_builtin(name, &values, span)
            }
            None => self.call_named(name, values, span),
        }
    }

    /// A prelude function. A wrong argument count is reported against the prelude's
    /// own signature.
    fn call_builtin(path: &str, args: &[Value], span: Span) -> Flowing {
        match stdlib::call_function(path, args) {
            Some(result) => result.map_err(|e| fail(e, span)),
            None => Err(fail(
                EvalError::Arity {
                    name: path.to_string(),
                    expected: prelude::function(path)
                        .and_then(|f| f.arity.first().copied())
                        .unwrap_or(0),
                    got: args.len(),
                },
                span,
            )),
        }
    }

    /// `a.b(args)`: an effect operation, a variant constructor, a capability
    /// operation, or a method on a value — tried in that order.
    fn call_dotted(
        &mut self,
        callee: &'a Expr,
        base: &'a Expr,
        method: &'a Ident,
        args: &'a [Arg],
        span: Span,
    ) -> Flowing {
        let field = method.text.as_str();
        // An ambient effect operation: `random.next_u64()`, `io.print(x)`, … — unless a
        // local of the same name as the effect shadows it.
        if let Some(path) = dotted_path(callee) {
            let root = path.split('.').next().unwrap_or_default();
            if effects::is_operation(&path) && self.lookup(root).is_none() {
                let values = self.eval_args(args)?;
                return self.perform(&path, values, span);
            }
        }
        // `Shape.Circle(2.0)`: a variant with a payload.
        if let Some(owner) = self.enum_named(base) {
            let values = self.eval_args(args)?;
            return self.variant(owner, field, values, span);
        }
        // `json.parse(s)`, `Map.new()`: a prelude function, unless a local shadows
        // the namespace.
        if let Some(path) = dotted_path(callee) {
            let root = path.split('.').next().unwrap_or_default();
            if prelude::function(&path).is_some() && self.lookup(root).is_none() {
                let values = self.eval_args(args)?;
                return Self::call_builtin(&path, &values, span);
            }
        }
        // `xs.push(x)`: a mutating method writes through the variable it is called on.
        if self.mutable_receiver(base, field) {
            let values = self.eval_args(args)?;
            return self.mutate_in_place(base, field, &values, span);
        }
        let receiver = self.eval(base)?;
        if let Value::Capability { name, id } = &receiver {
            return self.capability_op(name, *id, field, args, span);
        }
        if let Value::Principal { principal } = &receiver {
            let values = self.eval_args(args)?;
            return self.principal_op(principal, field, &values, span);
        }
        let values = self.eval_args(args)?;
        match self.call_method(&receiver, field, &values, span) {
            Err(Flow::Fail(failure)) => Err(Flow::Fail(self.method_repair(
                failure,
                base,
                method,
                &receiver,
                values.len(),
            ))),
            result => result,
        }
    }

    /// The repair for a method call that failed on the value it was made on: the
    /// contents of an `Option` or a `Result` that have the method, the method of the
    /// value's kind that was meant, or the copying form of an in-place method.
    fn method_repair(
        &self,
        failure: RuntimeError,
        base: &Expr,
        method: &Ident,
        receiver: &Value,
        arity: usize,
    ) -> RuntimeError {
        let name = method.text.as_str();
        match &failure.error {
            EvalError::NoSuchMethod { .. } => {
                if let Some(inside) = repair::contents(receiver).map(repair::Contents::value) {
                    let has = |value: &Value| stdlib::method(value, name).is_some();
                    let meant = inside.map_or(repair::only_kind_with(name).is_some(), has);
                    if meant {
                        let needs = format!("`.{name}()`");
                        let kind = inside
                            .and_then(repair::kind_of)
                            .or_else(|| repair::only_kind_with(name));
                        return self.wrapped(receiver, base, needs, kind, failure.span);
                    }
                }
                let near = repair::kind_of(receiver)
                    .and_then(|kind| repair::nearest_method(kind, name, arity));
                match near {
                    Some(near) => failure.with_repair(
                        format!("call `{near}`, {}'s method for it", receiver.type_name()),
                        method.span,
                        near,
                    ),
                    None => failure,
                }
            }
            EvalError::InPlaceOnValue { .. } => match repair::copying(name) {
                Some(copy) => failure.with_repair(
                    format!(
                        "call `{copy}`, which gives back a changed copy, since nothing holds \
                         this value for `{name}` to change"
                    ),
                    method.span,
                    copy,
                ),
                None => failure,
            },
            _ => failure,
        }
    }

    /// An `Option` or a `Result` used where the value inside it was meant, and the
    /// edit that takes the value out: `?` where the running function gives back the
    /// same kind, `.unwrap()` where there is a value, and where there is none, a
    /// default of the kind that was needed.
    fn wrapped(
        &self,
        value: &Value,
        expr: &Expr,
        needs: String,
        kind: Option<prelude::Receiver>,
        span: Span,
    ) -> RuntimeError {
        let present = matches!(repair::contents(value), Some(repair::Contents::Value(_)));
        let failure = RuntimeError::new(
            EvalError::WrappedValue {
                value: repair::quoted(value),
                wrapper: repair::wrapper(value),
                needs,
                present,
            },
            span,
        );
        let at = Span::new(expr.span().end as usize, expr.span().end as usize);
        let written = wyrd_syntax::format::format_expression(expr, 0);
        if self.running_gives(value) {
            return failure.with_repair(
                format!("take the value out with `?`, passing a missing one up: `{written}?`"),
                at,
                "?",
            );
        }
        match (present, kind.and_then(repair::zero)) {
            (false, Some(zero)) => failure.with_repair(
                format!("give a default for when there is none: `{written}.unwrap_or({zero})`"),
                at,
                format!(".unwrap_or({zero})"),
            ),
            _ => failure.with_repair(
                format!(
                    "take the value out with `.unwrap()`, which stops the run if there is \
                     none: `{written}.unwrap()`"
                ),
                at,
                ".unwrap()",
            ),
        }
    }

    /// Whether the function running now is declared to give back the same kind of
    /// wrapper as `value`, so `?` can pass a missing value up to its caller.
    fn running_gives(&self, value: &Value) -> bool {
        let Some(running) = self.calls.last() else {
            return false;
        };
        let Some((sig, _)) = self.fns.get(&**running) else {
            return false; // a function literal: its `?` has no declared type to meet
        };
        let declared = match &sig.ret {
            Some(wyrd_syntax::ast::Type::Named { path, .. }) => {
                path.segments.last().map(|s| s.text.as_str())
            }
            _ => None,
        };
        match value {
            Value::Variant { owner, .. } => declared == Some(&**owner),
            _ => false,
        }
    }

    /// Whether `base` is a variable (or a field of one) currently holding a value with
    /// a mutating prelude method called `name`.
    fn mutable_receiver(&self, base: &Expr, name: &str) -> bool {
        if !prelude::is_mutating_method(name) {
            return false;
        }
        let mut fields = Vec::new();
        let Some(root) = place_path(base, &mut fields) else {
            return false;
        };
        self.lookup(root)
            .and_then(|value| field_ref(value, &fields))
            .and_then(|value| stdlib::method(value, name))
            .is_some_and(|m| m.mutating)
    }

    /// Run a mutating method on the slot `base` names. The arguments are evaluated
    /// first, and nothing else holds the collection while it is written, so an
    /// unshared list or map is updated in place rather than copied.
    fn mutate_in_place(&mut self, base: &Expr, name: &str, args: &[Value], span: Span) -> Flowing {
        let mut fields = Vec::new();
        let Some(root) = place_path(base, &mut fields) else {
            return Err(other("a mutating method needs a variable to write", span));
        };
        let Some(slot) = self.lookup_mut(root) else {
            return Err(fail(EvalError::Unbound(root.to_string()), span));
        };
        let slot = field_slot(slot, &fields).map_err(|e| other(e, span))?;
        let expected = stdlib::method(slot, name).map(|m| m.arity);
        if let Some(arities) = expected {
            if !arities.contains(&args.len()) {
                return Err(fail(
                    EvalError::Arity {
                        name: name.to_string(),
                        expected: arities.first().copied().unwrap_or(0),
                        got: args.len(),
                    },
                    span,
                ));
            }
        }
        let type_name = slot.type_name().to_string();
        match stdlib::call_mutating(slot, name, args) {
            Some(result) => result.map_err(|e| fail(e, span)),
            None => Err(fail(
                EvalError::NoSuchMethod {
                    kind: type_name,
                    method: name.to_string(),
                },
                span,
            )),
        }
    }

    /// A non-mutating prelude method on a value.
    fn call_method(&mut self, receiver: &Value, name: &str, args: &[Value], span: Span) -> Flowing {
        let Some(sig) = stdlib::method(receiver, name) else {
            return Err(fail(
                EvalError::NoSuchMethod {
                    kind: receiver.type_name().to_string(),
                    method: name.to_string(),
                },
                span,
            ));
        };
        if !sig.arity.contains(&args.len()) {
            return Err(fail(
                EvalError::Arity {
                    name: name.to_string(),
                    expected: sig.arity.first().copied().unwrap_or(0),
                    got: args.len(),
                },
                span,
            ));
        }
        if sig.mutating {
            return Err(fail(
                EvalError::InPlaceOnValue {
                    method: name.to_string(),
                },
                span,
            ));
        }
        if stdlib::is_higher_order(name) {
            return self.higher_order(receiver, name, &args[0], span);
        }
        match stdlib::call_pure(receiver, name, args) {
            Some(result) => result.map_err(|e| fail(e, span)),
            None => Err(fail(
                EvalError::NoSuchMethod {
                    kind: receiver.type_name().to_string(),
                    method: name.to_string(),
                },
                span,
            )),
        }
    }

    /// `map`, `filter`, `any`, `all`, `sorted_by`: list methods that call a function
    /// for each item.
    fn higher_order(&mut self, receiver: &Value, name: &str, f: &Value, span: Span) -> Flowing {
        let Value::List { items } = receiver else {
            return Err(other(
                format!("`.{name}` is not a method of {}", receiver.type_name()),
                span,
            ));
        };
        if !matches!(f, Value::Fn { .. } | Value::Closure { .. }) {
            return Err(other(
                format!("`{name}` needs a function, got {}", f.type_name()),
                span,
            ));
        }
        match name {
            "map" => {
                let mut out = Vec::with_capacity(items.len());
                for item in items.iter() {
                    out.push(self.call_value(f, vec![item.clone()], span)?);
                }
                Ok(Value::list(out))
            }
            "filter" => {
                let mut out = Vec::new();
                for item in items.iter() {
                    if self.predicate(f, item, name, span)? {
                        out.push(item.clone());
                    }
                }
                Ok(Value::list(out))
            }
            "any" | "all" => {
                let want = name == "any";
                for item in items.iter() {
                    if self.predicate(f, item, name, span)? == want {
                        return Ok(Value::bool(want));
                    }
                }
                Ok(Value::bool(!want))
            }
            _ => {
                let mut keyed = Vec::with_capacity(items.len());
                for item in items.iter() {
                    keyed.push((self.call_value(f, vec![item.clone()], span)?, item.clone()));
                }
                stdlib::sort_keyed(&mut keyed, |(key, _)| key).map_err(|e| fail(e, span))?;
                Ok(Value::list(
                    keyed.into_iter().map(|(_, item)| item).collect(),
                ))
            }
        }
    }

    fn predicate(&mut self, f: &Value, item: &Value, name: &str, span: Span) -> Result<bool, Flow> {
        match self.call_value(f, vec![item.clone()], span)? {
            Value::Bool { value } => Ok(value),
            other_value => Err(other(
                format!(
                    "the function given to `{name}` must return a Bool, got {}",
                    other_value.type_name()
                ),
                span,
            )),
        }
    }

    fn variant(&self, owner: &str, name: &str, payload: Vec<Value>, span: Span) -> Flowing {
        let Some(variants) = self.enums.get(owner) else {
            return Err(fail(EvalError::Unbound(owner.to_string()), span));
        };
        let Some(&(_, arity)) = variants.iter().find(|(v, _)| *v == name) else {
            return Err(other(format!("`{owner}` has no variant `{name}`"), span));
        };
        if arity != payload.len() {
            return Err(fail(
                EvalError::Arity {
                    name: format!("{owner}.{name}"),
                    expected: arity,
                    got: payload.len(),
                },
                span,
            ));
        }
        Ok(Value::variant(owner, name, payload))
    }

    /// Dispatch an operation on a capability value through the broker.
    ///
    /// `narrow` / `metered` / `read_only` / `revoke` are the governing operations
    /// (§9.4); anything else must be an operation the capability declares, and it is
    /// authorized before it can reach the world.
    fn capability_op(
        &mut self,
        cap_name: &str,
        id: usize,
        op: &str,
        args: &'a [Arg],
        span: Span,
    ) -> Flowing {
        let derived = |id| Value::Capability {
            name: cap_name.to_string(),
            id,
        };
        let is_fs = self
            .prelude_capability(cap_name)
            .is_some_and(|c| c.name == "Fs");
        match op {
            "narrow" if is_fs => {
                let values = self.eval_args(args)?;
                let Some(dir) = values.first().and_then(Value::as_str) else {
                    return Err(other(
                        "`narrow` on an `Fs` takes the directory to confine it to: \
                         `fs.narrow(dir: \"out\")`",
                        span,
                    ));
                };
                // A directory the capability cannot reach even as written is not
                // looked at. The result reaches nothing whatever is there: every use
                // of it is refused, as written, by the limit it tried to step outside.
                let lexical = self.host.fs_locate(dir);
                let real = if self.broker.reaches(id, &lexical) {
                    self.tell("Fs.narrow", dir, Some(id), span)?;
                    self.resolve(dir, span)?
                } else {
                    lexical.clone()
                };
                let root = Root {
                    lexical,
                    real,
                    written: dir.to_string(),
                    read: true,
                    write: true,
                };
                Ok(derived(self.broker.confine(id, root)))
            }
            "narrow" => {
                let mut hosts = Vec::new();
                for value in self.eval_args(args)? {
                    if let Value::List { items } = value {
                        hosts.extend(items.iter().map(ToString::to_string));
                    }
                }
                Ok(derived(self.broker.narrow(id, &hosts)))
            }
            "metered" => {
                let mut budget = 0u64;
                for value in self.eval_args(args)? {
                    if let Value::Int { value } = value {
                        budget = u64::try_from(value).unwrap_or(0);
                    }
                }
                Ok(derived(self.broker.meter(id, budget)))
            }
            "read_only" if is_fs => Ok(derived(self.broker.read_only(id))),
            "revoke" => {
                self.broker.revoke(id);
                Ok(Value::Unit)
            }
            _ => match self.prelude_capability(cap_name) {
                Some(capability) => self.world_op(capability, id, op, args, span),
                None => self.declared_op(cap_name, id, op, args, span),
            },
        }
    }

    /// The principal acting now.
    fn acting(&self) -> &Principal {
        self.acting.last().unwrap_or(&self.config.principal)
    }

    /// The first principal in `principal`'s lineage, root first, that has been revoked.
    fn revoked_in(&self, principal: &Principal) -> Option<Principal> {
        if self.revoked.is_empty() {
            return None;
        }
        principal
            .lineage()
            .into_iter()
            .find(|p| self.revoked.contains(&p.id()))
    }

    /// A method of a principal (§9.5). Each is a row of the prelude, with the
    /// interpreter as its implementation, since revocation is the interpreter's state.
    fn principal_op(
        &mut self,
        principal: &Principal,
        name: &str,
        args: &[Value],
        span: Span,
    ) -> Flowing {
        let Some(sig) = prelude::METHODS
            .iter()
            .find(|m| m.receiver == prelude::Receiver::Principal && m.name == name)
        else {
            return Err(other(
                format!("`.{name}` is not a method of Principal"),
                span,
            ));
        };
        if !sig.arity.contains(&args.len()) {
            return Err(fail(
                EvalError::Arity {
                    name: name.to_string(),
                    expected: sig.arity.first().copied().unwrap_or(0),
                    got: args.len(),
                },
                span,
            ));
        }
        let link = principal.link();
        Ok(match name {
            "derive" => {
                let Some(spec) = args.first().and_then(Value::as_str) else {
                    return Err(other(
                        "`derive` takes the principal to derive as text: \
                         me.derive(\"agent:patchbot\")",
                        span,
                    ));
                };
                let derived = principal
                    .derive(spec)
                    .map_err(|why| other(format!("cannot derive `{spec}`: {why}"), span))?;
                Value::Principal { principal: derived }
            }
            "revoke" => {
                let acting = self.acting().clone();
                if !principal.descends_from(&acting) {
                    return Err(fail(
                        EvalError::PrincipalRefused(format!(
                            "code acting as `{acting}` can revoke only a principal derived \
                             from it, and `{principal}` is not"
                        )),
                        span,
                    ));
                }
                self.revoked.insert(principal.id());
                Value::Unit
            }
            "is_revoked" => Value::bool(self.revoked_in(principal).is_some()),
            "chain" => Value::str(principal.to_string()),
            "kind" => Value::str(link.kind().label()),
            "name" => Value::str(link.name()),
            "version" => Value::option(link.version().map(Value::str)),
            _ => Value::str(principal.id().to_hex()),
        })
    }

    /// `as principal { … }`: run the block as `principal`, which has to be the principal
    /// acting now or one derived from it, none of whose lineage is revoked (§9.5). A
    /// principal can narrow who it acts as, never widen it: code acting as an agent
    /// cannot act as the person it acts for, nor as a sibling.
    fn eval_as(&mut self, principal: &'a Expr, body: &'a Block, span: Span) -> Flowing {
        let target = match self.eval(principal)? {
            Value::Principal { principal } => principal,
            value => {
                return Err(other(
                    format!("`as` takes a Principal, not {}", value.type_name()),
                    span,
                ))
            }
        };
        let acting = self.acting().clone();
        if !target.is_or_descends_from(&acting) {
            return Err(fail(
                EvalError::PrincipalRefused(format!(
                    "code acting as `{acting}` cannot act as `{target}`: a principal acts \
                     only as itself or as one derived from it"
                )),
                span,
            ));
        }
        if let Some(revoked) = self.revoked_in(&target) {
            return Err(fail(
                EvalError::PrincipalRefused(format!(
                    "`{target}` cannot act: `{revoked}` was revoked"
                )),
                span,
            ));
        }
        self.acting.push(target);
        let result = self.eval_block(body);
        self.acting.pop();
        result
    }

    /// Ask the broker, turning a refusal into the failure that stops the run. A
    /// denial is not an error value a program can catch and work around: a program
    /// reaching past its grant is outside what it was written to assume (§9.7).
    fn authorize(&mut self, id: usize, access: Access, span: Span) -> Result<(), Flow> {
        self.broker.authorize(id, access).map_err(|denial| {
            fail(
                EvalError::Denied {
                    message: denial.to_string(),
                    grant: denial.grant_flag(),
                },
                span,
            )
        })
    }

    /// Ask the broker without spending budget: the check made before anything
    /// preliminary is done on an operation's behalf.
    fn check(&self, id: usize, access: Access, span: Span) -> Result<(), Flow> {
        self.broker.check(id, access).map_err(|denial| {
            fail(
                EvalError::Denied {
                    message: denial.to_string(),
                    grant: denial.grant_flag(),
                },
                span,
            )
        })
    }

    fn unknown_operation(cap_name: &str, op: &str, span: Span) -> Flow {
        let denial = broker::Denial::UnknownOperation {
            name: cap_name.to_string(),
            operation: op.to_string(),
        };
        fail(
            EvalError::Denied {
                message: denial.to_string(),
                grant: None,
            },
            span,
        )
    }

    /// The real location of a path, or the failure that stops the run: a path with no
    /// single real location cannot be checked against any grant.
    fn resolve(&mut self, path: &str, span: Span) -> Result<std::path::PathBuf, Flow> {
        let resolved = self.host.fs_resolve(path);
        self.halt_check(span)?;
        resolved.map_err(|why| {
            fail(
                EvalError::Denied {
                    message: format!("`{path}` cannot be resolved: {why}"),
                    grant: None,
                },
                span,
            )
        })
    }

    /// Tell the host what the interactions that follow are for: the operation, what
    /// the program named, the authority it used, and who is acting (§13.4) — after
    /// making sure that whoever is acting may still act at all.
    fn tell(
        &mut self,
        operation: &str,
        target: &str,
        capability: Option<usize>,
        span: Span,
    ) -> Result<(), Flow> {
        let acting = self.acting().clone();
        if let Some(revoked) = self.revoked_in(&acting) {
            return Err(fail(
                EvalError::PrincipalRefused(format!(
                    "`{acting}` cannot act: `{revoked}` was revoked"
                )),
                span,
            ));
        }
        let authority = capability.map_or_else(Vec::new, |id| self.broker.lineage(id));
        self.host.provenance(&Provenance {
            operation: operation.to_string(),
            target: target.to_string(),
            authority,
            principal: acting.to_string(),
            calls: self.calls.iter().map(ToString::to_string).collect(),
            ran: std::mem::take(&mut self.ran)
                .into_iter()
                .map(|name| name.to_string())
                .collect(),
        });
        Ok(())
    }

    /// Tell the host the run has ended, with the definitions that ran after its last
    /// operation: a recording keeps them with the run's end, so every definition that
    /// ran is on the record (§13.4).
    fn tell_end(&mut self) {
        let ran = std::mem::take(&mut self.ran)
            .into_iter()
            .map(|name| name.to_string())
            .collect();
        self.host.provenance(&Provenance {
            operation: "end".to_string(),
            principal: self.acting().to_string(),
            ran,
            ..Provenance::default()
        });
    }

    /// Stop the run if its host says it has to stop: a replay that has diverged,
    /// a journal that can no longer be written.
    fn halt_check(&mut self, span: Span) -> Result<(), Flow> {
        match self.host.halted() {
            Some(reason) => Err(fail(EvalError::Halted(reason), span)),
            None => Ok(()),
        }
    }

    /// An operation is about to reach the world: hold it to the entry point's row,
    /// and count it. The row an auditor reads bounds what a run did, for capability
    /// operations as for ambient ones.
    fn reach(&mut self, effect: &str, span: Span) -> Result<(), Flow> {
        if let Some(bound) = &self.config.effect_bound {
            if !bound.contains(effect) {
                let row: Vec<&str> = bound.iter().map(String::as_str).collect();
                return Err(fail(
                    EvalError::EffectOutsideRow {
                        effect: effect.to_string(),
                        row: row.join(", "),
                    },
                    span,
                ));
            }
        }
        self.performances += 1;
        Ok(())
    }

    /// An operation on a capability the module declares. The broker governs it —
    /// narrowing, metering, and revocation all apply — and only a handler can say
    /// what it does, since nothing outside the program implements it.
    fn declared_op(
        &mut self,
        cap_name: &str,
        id: usize,
        op: &str,
        args: &'a [Arg],
        span: Span,
    ) -> Flowing {
        let declared = self
            .capabilities
            .get(cap_name)
            .is_some_and(|ops| ops.contains(op));
        if !declared {
            return Err(Self::unknown_operation(cap_name, op, span));
        }
        let values = self.eval_args(args)?;
        // The target host, where the operation names one — the point at which a
        // narrowed capability actually bites.
        let host = values
            .iter()
            .find_map(|v| v.as_str().and_then(broker::host_of));
        let access = host
            .as_deref()
            .map_or(Access::Operation, |host| Access::Host { host, port: None });
        self.authorize(id, access, span)?;
        let path = format!("{cap_name}.{op}");
        if self.has_handler(&path) {
            return self.perform(&path, values, span);
        }
        Err(fail(
            EvalError::Unimplemented {
                capability: cap_name.to_string(),
                operation: op.to_string(),
            },
            span,
        ))
    }

    /// An operation on one of the prelude's capabilities: authorized by the broker,
    /// then answered by a handler if one is installed, and by the host otherwise.
    fn world_op(
        &mut self,
        capability: &'static prelude::Capability,
        id: usize,
        op: &str,
        args: &'a [Arg],
        span: Span,
    ) -> Flowing {
        let Some(operation) = capability.operations.iter().find(|o| o.name == op) else {
            return Err(Self::unknown_operation(capability.name, op, span));
        };
        let values = self.eval_args(args)?;
        let path = format!("{}.{op}", capability.name);
        if !operation.arity.contains(&values.len()) {
            return Err(fail(
                EvalError::Arity {
                    name: path,
                    expected: operation.arity.first().copied().unwrap_or(0),
                    got: values.len(),
                },
                span,
            ));
        }
        if capability.name == "Fs" {
            self.fs_op(id, operation, &path, values, span)
        } else {
            self.net_op(id, operation, &path, values, span)
        }
    }

    fn fs_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        values: Vec<Value>,
        span: Span,
    ) -> Flowing {
        let Some(written) = values.first().and_then(Value::as_str).map(str::to_string) else {
            return Err(other(format!("`{path}` takes a path as text"), span));
        };
        let write = operation.effect == "io.fs.write";
        // First the path as written, before the filesystem is asked anything: asking
        // where a path leads can itself reach out (a network share is contacted just
        // to see whether a file is there), so a path outside the grant on its face is
        // refused without the question.
        let place = self.host.fs_locate(&written);
        let as_written = Access::Written {
            place: &place,
            written: &written,
            write,
        };
        self.check(id, as_written, span)?;
        // An operation that will reach the world is held to the entry point's row
        // before the filesystem is asked anything on its behalf, even where its path
        // leads. One a handler answers reaches nothing itself.
        let handled = self.has_handler(path);
        if !handled {
            self.reach(operation.effect, span)?;
        }
        self.tell(path, &written, Some(id), span)?;
        // Then where it really is: a symbolic link or a `..` that leads out of the
        // granted directory is seen for what it is.
        let real = self.resolve(&written, span)?;
        let access = Access::Path {
            real: &real,
            written: &written,
            write,
        };
        self.authorize(id, access, span)?;
        if handled {
            return self.perform(path, values, span);
        }
        if operation.name == "exists" {
            let there = self.host.fs_exists(&real);
            self.halt_check(span)?;
            return Ok(Value::bool(there));
        }
        let outcome = match operation.name {
            "read" => self.host.fs_read(&real).map(Value::str),
            "write" => {
                let Some(text) = values.get(1).and_then(Value::as_str) else {
                    return Err(other(format!("`{path}` writes text"), span));
                };
                self.host.fs_write(&real, text).map(|()| Value::Unit)
            }
            _ => self
                .host
                .fs_list(&real)
                .map(|names| Value::list(names.into_iter().map(Value::str).collect())),
        };
        self.halt_check(span)?;
        Ok(as_result(outcome))
    }

    fn net_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        values: Vec<Value>,
        span: Span,
    ) -> Flowing {
        let post = operation.name == "post";
        let Some(text) = values.first().and_then(Value::as_str) else {
            return Err(other(format!("`{path}` takes a URL as text"), span));
        };
        let mut url = match Url::parse(text) {
            Ok(url) => url,
            Err(why) => {
                return Ok(as_result(Err(format!(
                    "`{text}` is not a usable URL: {why}"
                ))))
            }
        };
        let mut body = None;
        if post {
            let Some(text) = values.get(1).and_then(Value::as_str) else {
                return Err(other(format!("`{path}` sends a text body"), span));
            };
            body = Some(text.to_string());
        }
        let mut headers = Vec::new();
        match values.get(if post { 2 } else { 1 }) {
            None => {}
            Some(Value::Map { entries }) => {
                for (name, value) in entries.iter() {
                    let (name, value) = (name.to_value().to_string(), value.to_string());
                    if let Some(problem) = header_problem(&name, &value) {
                        return Ok(as_result(Err(problem)));
                    }
                    headers.push((name, value));
                }
            }
            Some(_) => return Err(other(format!("`{path}` takes its headers as a map"), span)),
        }
        let mut method = if post { "POST" } else { "GET" };

        // The first hop is authorized before a handler may answer in the host's place.
        let first = Access::Host {
            host: &url.host,
            port: Some(url.port),
        };
        self.authorize(id, first, span)?;
        if self.has_handler(path) {
            return self.perform(path, values, span);
        }
        self.tell(path, text, Some(id), span)?;
        for hop in 0..=MAX_REDIRECTS {
            if hop > 0 {
                // A redirect is a new request to wherever it points, so it is
                // authorized like one: a granted host cannot bounce a request to a
                // host that was not granted.
                let next = Access::Host {
                    host: &url.host,
                    port: Some(url.port),
                };
                self.authorize(id, next, span)?;
            }
            self.reach(operation.effect, span)?;
            let request = HttpRequest {
                method,
                url: url.to_string(),
                headers: headers.clone(),
                body: body.clone(),
            };
            let answered = self.host.http(&request);
            self.halt_check(span)?;
            let response = match answered {
                Ok(response) => response,
                Err(why) => return Ok(as_result(Err(why))),
            };
            let location = matches!(response.status, 301 | 302 | 303 | 307 | 308)
                .then(|| response.header("location").map(str::to_string))
                .flatten();
            let Some(location) = location else {
                return Ok(as_result(Ok(response_value(response))));
            };
            let next = match url.join(&location) {
                Ok(next) => next,
                Err(why) => {
                    let message =
                        format!("redirected to `{location}`, which cannot be followed: {why}");
                    return Ok(as_result(Err(message)));
                }
            };
            // 303 always, and 301 / 302 after a POST, continue as a GET without the
            // body, as every client does; 307 and 308 repeat the request as it was.
            if response.status == 303 || (method == "POST" && response.status < 303) {
                method = "GET";
                body = None;
            }
            // Credentials the program addressed to one origin do not follow a
            // redirect to another.
            if !next.same_origin(&url) {
                headers.retain(|(name, _)| !is_credential_header(name));
            }
            url = next;
        }
        Ok(as_result(Err(format!(
            "more than {MAX_REDIRECTS} redirects"
        ))))
    }

    // --- Effects and handlers ---------------------------------------------------

    /// Whether any installed handler answers `path`.
    fn has_handler(&self, path: &str) -> bool {
        self.handlers
            .iter()
            .any(|frame| frame.arms.iter().any(|a| a.operation.dotted() == path))
    }

    fn eval_handle(&mut self, body: &'a Expr, arms: &'a [HandlerArm]) -> Flowing {
        let id = self.next_handler;
        self.next_handler += 1;
        self.handlers.push(HandlerFrame {
            id,
            arms,
            env: self.env.clone(),
        });
        let result = self.eval(body);
        self.handlers.pop();
        match result {
            Err(Flow::Abort { handler, value }) if handler == id => Ok(value),
            other_result => other_result,
        }
    }

    /// Perform an effect operation: find the innermost matching handler, or fall back
    /// to the interpreter's outermost (Weft-role) handler.
    fn perform(&mut self, path: &str, args: Vec<Value>, span: Span) -> Flowing {
        self.performances += 1;
        let Some(index) = self
            .handlers
            .iter()
            .rposition(|frame| frame.arms.iter().any(|a| a.operation.dotted() == path))
        else {
            return self.default_handler(path, &args, span);
        };
        let handler = self.handlers[index].id;
        let arms = self.handlers[index].arms;
        let Some(arm) = arms.iter().find(|a| a.operation.dotted() == path) else {
            return self.default_handler(path, &args, span);
        };
        let scope: Scope = arm
            .params
            .iter()
            .map(|p| p.text.clone())
            .zip(args)
            .collect();

        // The arm body runs in the handler's *defining* environment, and with the
        // handler stack truncated below this frame so a handler does not answer its
        // own performances.
        let mut arm_env = self.handlers[index].env.clone();
        arm_env.push(scope);
        let saved_env = std::mem::replace(&mut self.env, arm_env);
        let deeper = self.handlers.split_off(index);
        self.resume_stack.push(0);
        let result = self.eval(&arm.body);
        let resumed = self.resume_stack.pop().unwrap_or(0) > 0;
        self.handlers.extend(deeper);
        self.env = saved_env;

        match result {
            // A tail `resume(v)` is exactly "the performance evaluates to `v`" — sound
            // because the static check guarantees it is tail-positioned and used once.
            Ok(value) if resumed => Ok(value),
            // No resume: the handled computation is abandoned, and the `handle`
            // evaluates to the arm's value.
            Ok(value) => Err(Flow::Abort { handler, value }),
            Err(Flow::Return(_) | Flow::Break | Flow::Continue) => Err(other(
                "control flow cannot leave a handler arm except by resuming or finishing",
                span,
            )),
            Err(flow) => Err(flow),
        }
    }

    fn resume(&mut self, args: &'a [Arg], span: Span) -> Flowing {
        let Some(uses) = self.resume_stack.last().copied() else {
            return Err(other("`resume` is only valid inside a handler arm", span));
        };
        if uses > 0 {
            return Err(fail(EvalError::ContinuationReused, span));
        }
        if let Some(slot) = self.resume_stack.last_mut() {
            *slot += 1;
        }
        match args.first() {
            Some(arg) => self.eval(&arg.value),
            None => Ok(Value::Unit),
        }
    }

    /// Weft's role: the outermost handler for effects nothing else caught (§9.3).
    fn default_handler(&mut self, path: &str, args: &[Value], span: Span) -> Flowing {
        if let (Some(bound), Some(op)) = (&self.config.effect_bound, effects::lookup(path)) {
            if !bound.contains(op.effect) {
                let row: Vec<&str> = bound.iter().map(String::as_str).collect();
                return Err(fail(
                    EvalError::EffectOutsideRow {
                        effect: op.effect.to_string(),
                        row: row.join(", "),
                    },
                    span,
                ));
            }
        }
        match path {
            "random.next_u64" => {
                let raw = self.rng.next_u64();
                Ok(Value::int(i64::try_from(raw >> 1).unwrap_or(i64::MAX)))
            }
            "random.next_int" => {
                let bound = args.first().and_then(Value::as_int).unwrap_or(0);
                Ok(Value::int(self.rng.next_int(bound)))
            }
            "clock.sleep" => {
                let ms = args
                    .first()
                    .and_then(Value::as_int)
                    .filter(|ms| (0..=MAX_SLEEP_MS).contains(ms))
                    .ok_or_else(|| {
                        fail(
                            EvalError::Other(format!(
                                "`clock.sleep` waits a whole number of milliseconds from 0 to {MAX_SLEEP_MS}"
                            )),
                            span,
                        )
                    })?;
                if self.config.real_clock {
                    self.tell("clock.sleep", "", None, span)?;
                    self.host.sleep_ms(ms.unsigned_abs());
                    self.halt_check(span)?;
                } else {
                    self.slept_ms = self.slept_ms.saturating_add(ms);
                }
                Ok(Value::Unit)
            }
            "clock.now" if self.config.real_clock => {
                self.tell("clock.now", "", None, span)?;
                let now = self.host.now_ms();
                self.halt_check(span)?;
                Ok(Value::int(now))
            }
            "clock.now" => Ok(Value::int(
                self.config.clock_start_ms.saturating_add(self.slept_ms),
            )),
            // The program's environment is what the operator named for this run, and
            // nothing else: a variable they did not name does not exist (§13.8).
            "env.get" => {
                let name = args.first().and_then(Value::as_str).unwrap_or_default();
                let value = match self.config.env.get(name) {
                    Some(Some(value)) => Some(value.clone()),
                    Some(None) => {
                        let name = name.to_string();
                        self.tell("env.get", &name, None, span)?;
                        let value = self.host.env(&name);
                        self.halt_check(span)?;
                        value
                    }
                    None => None,
                };
                Ok(Value::option(value.map(Value::str)))
            }
            "io.print" => {
                let line = args.first().map_or(String::new(), ToString::to_string);
                self.output.push(line);
                Ok(Value::Unit)
            }
            _ => Err(fail(EvalError::UnhandledEffect(path.to_string()), span)),
        }
    }

    // --- Statements and blocks --------------------------------------------------

    fn eval_block(&mut self, block: &'a Block) -> Flowing {
        self.env.push(Scope::new());
        let result = self.eval_block_inner(block);
        self.env.pop();
        result
    }

    fn eval_block_inner(&mut self, block: &'a Block) -> Flowing {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    let value = self.eval(value)?;
                    self.bind(&name.text, value);
                }
                Stmt::Expr { expr, .. } => {
                    self.eval(expr)?;
                }
                Stmt::Assign {
                    target,
                    op,
                    value,
                    span,
                } => {
                    let value = self.eval(value)?;
                    self.assign(target, *op, value, *span)?;
                }
            }
        }
        match &block.tail {
            Some(tail) => self.eval(tail),
            None => Ok(Value::Unit),
        }
    }

    /// `x = v`, `x.a.b = v`, `x += v`. Writing a field of a shared record copies just
    /// that record (copy-on-write); no other name sees the change.
    fn assign(
        &mut self,
        target: &Expr,
        op: AssignOp,
        value: Value,
        span: Span,
    ) -> Result<(), Flow> {
        let mut fields = Vec::new();
        let Some(root) = place_path(target, &mut fields) else {
            return Err(other(
                "only a variable or one of its fields can be assigned",
                span,
            ));
        };
        let Some(slot) = self.lookup_mut(root) else {
            return Err(fail(EvalError::Unbound(root.to_string()), span));
        };
        let slot = field_slot(slot, &fields).map_err(|e| other(e, span))?;
        let updated = match op {
            AssignOp::Set => value,
            AssignOp::Add => ops::compound(BinOp::Add, slot, &value).map_err(|e| fail(e, span))?,
            AssignOp::Sub => ops::compound(BinOp::Sub, slot, &value).map_err(|e| fail(e, span))?,
        };
        *slot = updated;
        Ok(())
    }

    // --- Expressions ------------------------------------------------------------

    fn eval(&mut self, expr: &'a Expr) -> Flowing {
        self.tick(expr.span())?;
        match expr {
            Expr::Lit { value, span } => ops::literal(value).map_err(|e| fail(e, *span)),
            Expr::Name { ident, span } => self.eval_name(&ident.text, *span),
            Expr::Field { base, field, span } => self.eval_field(base, &field.text, *span),
            Expr::Call { callee, args, span } => self.eval_call(callee, args, *span),
            Expr::Unary { op, expr, span } => {
                let value = self.eval(expr)?;
                ops::unary(*op, value).map_err(|e| fail(e, *span))
            }
            Expr::Binary { op, lhs, rhs, span } => self.eval_binary(*op, lhs, rhs, *span),
            Expr::Try { expr, span } => self.eval_try(expr, *span),
            Expr::List { elems, .. } => {
                let mut items = Vec::with_capacity(elems.len());
                for elem in elems {
                    items.push(self.eval(elem)?);
                }
                Ok(Value::list(items))
            }
            Expr::Record { name, fields, span } => self.eval_record(&name.text, fields, *span),
            Expr::Closure {
                params, body, span, ..
            } => Ok(self.make_closure(params, body, *span)),
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => {
                let value = self.eval(scrutinee)?;
                self.eval_match(&value, arms, *span)
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                if self.condition(cond)? {
                    self.eval_block(then_block)
                } else if let Some(other_branch) = else_branch {
                    self.eval(other_branch)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Block { block, .. } => self.eval_block(block),
            Expr::While { cond, body, .. } => self.eval_while(cond, body),
            Expr::For {
                var,
                iter,
                body,
                span,
                ..
            } => self.eval_for(&var.text, iter, body, *span),
            Expr::Return { value, .. } => {
                let value = match value {
                    Some(value) => self.eval(value)?,
                    None => Value::Unit,
                };
                Err(Flow::Return(value))
            }
            Expr::Break { .. } => Err(Flow::Break),
            Expr::Continue { .. } => Err(Flow::Continue),
            Expr::Handle { body, arms, .. } => self.eval_handle(body, arms),
            Expr::As {
                principal,
                body,
                span,
            } => self.eval_as(principal, body, *span),
            // Elaborated into explicit arguments before a run (§9.4); never evaluated.
            Expr::Grant { span, .. } => Err(other(
                "a grant context is elaborated into explicit arguments before a run",
                *span,
            )),
            Expr::Error { span } => Err(other("cannot run a program with parse errors", *span)),
        }
    }

    fn eval_name(&mut self, name: &str, span: Span) -> Flowing {
        if let Some(value) = self.lookup(name) {
            return Ok(value.clone());
        }
        if name == "None" {
            return Ok(Value::none());
        }
        // A top-level function named bare is a function value.
        if self.fns.contains_key(name) {
            return Ok(Value::Fn {
                name: name.to_string(),
            });
        }
        Err(fail(EvalError::Unbound(name.to_string()), span))
    }

    fn eval_field(&mut self, base: &'a Expr, field: &str, span: Span) -> Flowing {
        // `Risk.Low`: a payload-free variant of a declared enum.
        if let Some(owner) = self.enum_named(base) {
            return self.variant(owner, field, Vec::new(), span);
        }
        let value = self.eval(base)?;
        if let Value::Record { name, fields } = &value {
            return fields
                .iter()
                .find(|(f, _)| &**f == field)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| {
                    fail(
                        EvalError::NoSuchField {
                            owner: format!("`{name}`"),
                            field: field.to_string(),
                        },
                        span,
                    )
                });
        }
        // `found.x`, where `found` is `Some(point)`: the field of what is inside.
        if repair::contents(&value).is_some() {
            let needs = format!("`.{field}`");
            return Err(Flow::Fail(self.wrapped(&value, base, needs, None, span)));
        }
        Err(fail(
            EvalError::NoSuchField {
                owner: value.type_name().to_string(),
                field: field.to_string(),
            },
            span,
        ))
    }

    fn eval_binary(&mut self, op: BinOp, lhs: &'a Expr, rhs: &'a Expr, span: Span) -> Flowing {
        if matches!(op, BinOp::And | BinOp::Or) {
            // Short-circuit: the right side runs only when it decides the result.
            let left = self.boolean(lhs, op)?;
            if left == (op == BinOp::Or) {
                return Ok(Value::bool(left));
            }
            return Ok(Value::bool(self.boolean(rhs, op)?));
        }
        let l = self.eval(lhs)?;
        let r = self.eval(rhs)?;
        ops::binary(op, &l, &r).map_err(|e| {
            // `m.get(k) + 1`: one side wraps the value the operator needed.
            if matches!(e, EvalError::BadOperands { .. }) {
                let wrapped = |v: &Value| repair::contents(v).is_some();
                let needs = format!("`{}`", op.symbol());
                if wrapped(&l) && !wrapped(&r) {
                    return Flow::Fail(self.wrapped(&l, lhs, needs, repair::kind_of(&r), span));
                }
                if wrapped(&r) && !wrapped(&l) {
                    return Flow::Fail(self.wrapped(&r, rhs, needs, repair::kind_of(&l), span));
                }
            }
            fail(e, span)
        })
    }

    fn boolean(&mut self, expr: &'a Expr, op: BinOp) -> Result<bool, Flow> {
        match self.eval(expr)? {
            Value::Bool { value } => Ok(value),
            v => Err(other(
                format!(
                    "`{}` needs Bool operands, got {}",
                    op.symbol(),
                    v.type_name()
                ),
                expr.span(),
            )),
        }
    }

    fn condition(&mut self, cond: &'a Expr) -> Result<bool, Flow> {
        match self.eval(cond)? {
            Value::Bool { value } => Ok(value),
            v => Err(other(
                format!("a condition must be a Bool, got {}", v.type_name()),
                cond.span(),
            )),
        }
    }

    /// `e?` — unwrap `Ok` / `Some`, or return the `Err` / `None` from the enclosing
    /// function (§9.7). Propagation is a return, so it runs no further code here.
    fn eval_try(&mut self, expr: &'a Expr, span: Span) -> Flowing {
        let value = self.eval(expr)?;
        if let Value::Variant {
            owner,
            name,
            payload,
        } = &value
        {
            match (&**owner, &**name) {
                (value::RESULT, "Ok") | (value::OPTION, "Some") if payload.len() == 1 => {
                    return Ok(payload[0].clone());
                }
                (value::RESULT, "Err") | (value::OPTION, "None") => {
                    return Err(Flow::Return(value));
                }
                _ => {}
            }
        }
        Err(other(
            format!("`?` needs a Result or an Option, got {}", value.type_name()),
            span,
        ))
    }

    fn eval_record(&mut self, name: &str, inits: &'a [FieldInit], span: Span) -> Flowing {
        let Some(declared) = self.structs.get(name).cloned() else {
            return Err(fail(EvalError::Unbound(name.to_string()), span));
        };
        let mut given: Vec<(&str, Value)> = Vec::with_capacity(inits.len());
        for init in inits {
            if !declared.contains(&init.name.text.as_str()) {
                return Err(other(
                    format!("`{name}` has no field `{}`", init.name.text),
                    init.span,
                ));
            }
            if given.iter().any(|(f, _)| *f == init.name.text) {
                return Err(other(
                    format!("field `{}` is given twice", init.name.text),
                    init.span,
                ));
            }
            let value = self.eval(&init.value)?;
            given.push((init.name.text.as_str(), value));
        }
        // Fields are stored in declaration order, so two literals that list the same
        // fields differently build equal records.
        let mut fields = Vec::with_capacity(declared.len());
        for field in declared {
            let Some(index) = given.iter().position(|(f, _)| *f == field) else {
                return Err(other(format!("`{name}` is missing field `{field}`"), span));
            };
            let (_, value) = given.swap_remove(index);
            fields.push((Arc::from(field), value));
        }
        Ok(Value::Record {
            name: name.into(),
            fields: Arc::new(fields),
        })
    }

    fn eval_match(&mut self, value: &Value, arms: &'a [Arm], span: Span) -> Flowing {
        for arm in arms {
            let mut bindings = Vec::new();
            if ops::matches(&arm.pattern, value, &mut bindings) {
                self.env.push(bindings.into_iter().collect());
                let result = self.eval(&arm.body);
                self.env.pop();
                return result;
            }
        }
        Err(fail(EvalError::NoMatchingArm, span))
    }

    fn eval_while(&mut self, cond: &'a Expr, body: &'a Block) -> Flowing {
        while self.condition(cond)? {
            match self.eval_block(body) {
                Ok(_) | Err(Flow::Continue) => {}
                Err(Flow::Break) => break,
                Err(flow) => return Err(flow),
            }
        }
        Ok(Value::Unit)
    }

    fn eval_for(&mut self, var: &str, iter: &'a Expr, body: &'a Block, span: Span) -> Flowing {
        let collection = self.eval(iter)?;
        let Some(items) = ops::iteration_items(&collection) else {
            return Err(other(
                format!("cannot iterate over a {}", collection.type_name()),
                span,
            ));
        };
        for item in items.iter() {
            self.env
                .push(Scope::from([(var.to_string(), item.clone())]));
            let result = self.eval_block(body);
            self.env.pop();
            match result {
                Ok(_) | Err(Flow::Continue) => {}
                Err(Flow::Break) => break,
                Err(flow) => return Err(flow),
            }
        }
        Ok(Value::Unit)
    }
}

/// The variable an assignment writes and the field path beneath it: `x.a.b` is
/// `x` with `[a, b]`.
fn place_path<'e>(target: &'e Expr, fields: &mut Vec<&'e str>) -> Option<&'e str> {
    match target {
        Expr::Name { ident, .. } => Some(&ident.text),
        Expr::Field { base, field, .. } => {
            let root = place_path(base, fields)?;
            fields.push(&field.text);
            Some(root)
        }
        _ => None,
    }
}

/// The value `fields` names beneath `value`, without writing anything.
fn field_ref<'v>(mut value: &'v Value, fields: &[&str]) -> Option<&'v Value> {
    for field in fields {
        let Value::Record { fields, .. } = value else {
            return None;
        };
        value = fields
            .iter()
            .find(|(f, _)| &**f == *field)
            .map(|(_, v)| v)?;
    }
    Some(value)
}

/// The slot `fields` names beneath `slot`, copying any shared record on the way down.
fn field_slot<'v>(mut slot: &'v mut Value, fields: &[&str]) -> Result<&'v mut Value, String> {
    for field in fields {
        let Value::Record { name, fields } = slot else {
            return Err(format!("{} has no field `{field}`", slot.type_name()));
        };
        let name = Arc::clone(name);
        slot = match Arc::make_mut(fields)
            .iter_mut()
            .find(|(f, _)| &**f == *field)
        {
            Some((_, value)) => value,
            None => return Err(format!("`{name}` has no field `{field}`")),
        };
    }
    Ok(slot)
}

/// The dotted path of a call's callee when it is a chain of field accesses over a
/// name (`random.next_u64`), else `None`.
fn dotted_path(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Name { ident, .. } => Some(ident.text.clone()),
        Expr::Field { base, field, .. } => {
            let base = dotted_path(base)?;
            Some(format!("{base}.{}", field.text))
        }
        _ => None,
    }
}

/// The name of a type, looking through `&` / `&mut`.
fn type_name(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.dotted(),
        Type::Ref { inner, .. } => type_name(inner),
    }
}

/// How many redirects a request follows before giving up.
const MAX_REDIRECTS: usize = 5;

/// Headers that say where a request goes or how it is framed. The URL decides those,
/// and the URL is what was authorized: a `Host` header naming another site would
/// reach it on the same server, and a framing header could split one request in two.
const TRANSPORT_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "expect",
    "te",
    "trailer",
    "keep-alive",
    "proxy-connection",
];

/// Why a header a program gave cannot be sent, if it cannot: shared with a session
/// embedding Weft, so a process is held to the same rules as a program.
#[must_use]
pub fn header_problem(name: &str, value: &str) -> Option<String> {
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if name.is_empty() || !name.chars().all(token) {
        return Some(format!("`{name}` is not a header name"));
    }
    if TRANSPORT_HEADERS
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
    {
        return Some(format!(
            "the `{name}` header is decided by the request's URL and body, and cannot be set"
        ));
    }
    if value.chars().any(char::is_control) {
        return Some(format!(
            "the `{name}` header's value contains a line break or control character"
        ));
    }
    None
}

/// Whether a header carries credentials, which must not follow a redirect to another
/// origin.
fn is_credential_header(name: &str) -> bool {
    ["authorization", "cookie", "proxy-authorization"]
        .iter()
        .any(|credential| name.eq_ignore_ascii_case(credential))
}

/// A host's outcome as the `Result` value a program sees: `Ok(value)` or
/// `Err(message)`.
fn as_result(outcome: Result<Value, String>) -> Value {
    match outcome {
        Ok(value) => Value::ok(value),
        Err(message) => Value::err(Value::str(message)),
    }
}

/// An HTTP response as the prelude's `Response` record.
fn response_value(response: HttpResponse) -> Value {
    let headers = response
        .headers
        .into_iter()
        .map(|(name, value)| (Key::Str(name.into()), Value::str(value)))
        .collect();
    Value::Record {
        name: "Response".into(),
        fields: Arc::new(vec![
            ("status".into(), Value::int(i64::from(response.status))),
            ("headers".into(), Value::map(headers)),
            ("body".into(), Value::str(response.body)),
        ]),
    }
}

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

mod actors;
pub mod broker;
pub mod compiled;
pub mod effects;
mod extract;
pub mod grants;
pub mod host;
pub mod labels;
mod ops;
pub mod outcome;
pub mod policy;
pub mod property;
pub mod pure;
mod repair;
mod stdlib;
mod toolchain;
pub mod url;
pub mod value;
// Read only where the platform's own paths are not Windows's (M23), and by its test.
#[cfg_attr(windows, allow(dead_code))]
mod winpath;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use wyrd_store::ContentHash;
pub use wyrd_store::{Principal, PrincipalError, PrincipalRecord};

use crate::broker::{Access, Exact, Given, Limit, Root};
use crate::url::Url;
use wyrd_check::prelude;
use wyrd_syntax::ast::{
    Arg, Arm, AssignOp, BinOp, Block, Expr, FieldInit, FnBody, FnSig, HandlerArm, Ident, Item,
    Module, Param, Stmt, Type,
};
use wyrd_syntax::Span;

pub use actors::{ActorStats, SUPERVISOR};
pub use broker::{Broker, CapId, Denial};
pub use compiled::{
    Alone, Answer, Back, Compile, Compiled, NativeCall, NativeLimits, NativeOutcome, Site,
};
pub use effects::{Operation, SplitMix64};
pub use grants::{ungranted, FsGrant, Grants, NetGrant, Ungranted};
pub use host::{
    dollars, Citation, Declassification, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, NoWorld, Price, Provenance,
};
pub use outcome::{Denied, Failure, Finished, NarrowsNothing, Outcome};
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
    /// Compile the module's core before the run starts, and call the compiled code for
    /// the functions in it (M20): `None` interprets everything. Compiled code performs no
    /// effects, so what the run does in the world — and records — is the same either way.
    pub compile: Option<Compile>,
    /// The policies the run is held to (M29, ADR-0034): every effect it performs is
    /// checked against their `deny effect` rules, and everything labeled it sends
    /// against their `deny flow` rules (M34), for the principal acting then. `None`
    /// holds it to none.
    pub policies: Option<std::sync::Arc<wyrd_check::policy::Policies>>,
    /// The operator's labels and clearances (M31, ADR-0036): what each source answers is
    /// labeled, and where labeled data may go. `None` labels no source and clears
    /// nothing, as for a run given no `--label` or `--clear`.
    pub labels: Option<std::sync::Arc<labels::Rules>>,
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
            compile: None,
            policies: None,
            labels: None,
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
    /// How the run's calls of compiled code went, when its core was compiled (M20).
    pub native: NativeStats,
    /// What the run's actors did (M24): nothing, for a run that spawned none.
    pub actors: ActorStats,
}

/// How a run's calls of compiled code went: how many the compiled code finished, and how
/// many it handed back to the interpreter — an argument it does not take, or a failure the
/// interpreter reports in full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NativeStats {
    /// Calls the compiled code finished.
    pub calls: u64,
    /// Calls it handed back to the interpreter.
    pub handed_back: u64,
    /// How many times compiled code asked the run to evaluate an expression for it
    /// (M20.6).
    pub called_back: u64,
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
    // A grant context is surface syntax, and so is a call of a standard function: what
    // runs is the explicit passing the one stands for (§9.4) and the capability
    // operation the other does (ADR-0041), the same tree `wyrd elaborate` prints.
    let elaborated;
    let module = if wyrd_check::needs_elaborating(module) {
        elaborated = wyrd_check::elaborate(module);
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
    // WebAssembly has no threads (M23): a component runs the interpreter on the thread
    // that called it, and the stack it was built with is the one `stack` names.
    #[cfg(target_family = "wasm")]
    return run_here(module, entry, config, stack, host);
    #[cfg(not(target_family = "wasm"))]
    let internal = |message: String| RuntimeError::new(EvalError::Other(message), module.span);
    #[cfg(not(target_family = "wasm"))]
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
    let compile = config.compile;
    let mut interp = Interpreter::new(module, config, host);
    interp.stack_budget = stack.saturating_sub(STACK_MARGIN);
    if let Some(compile) = compile {
        interp.compiled = Some(Rc::from(compile(module).map_err(|why| {
            RuntimeError::new(
                EvalError::Other(format!("compiling the module's core failed: {why}")),
                module.span,
            )
        })?));
    }
    let outcome = interp.root_grants(entry).and_then(|roots| {
        interp.hold_labels(module.span)?;
        interp.call_named(entry, roots, module.span)
    });
    interp.tell_end();
    let mut failure = match outcome {
        Ok(value) => {
            return Ok(Run {
                value,
                output: interp.output,
                performances: interp.performances,
                native: interp.native_stats,
                actors: interp.scheduler.stats,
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
    /// The labels each declared field adds to what is stored in it (M31): struct name →
    /// (field, labels), for the fields that declare any.
    field_labels: HashMap<&'a str, Vec<(&'a str, labels::Labels)>>,
    /// Whether values can carry labels in this run: the module declares a labeled field,
    /// the operator labels a source, or the operator grants a `Declassify`, whose result
    /// carries the labels it is told to keep (M32). Off, no value is ever wrapped, and
    /// an operation tests only this.
    labels_on: bool,
    /// The operator's labels and clearances, each path resolved (M31).
    held: labels::Held,
    /// Whether the module imports `declassify` from `std.labels` (M32): how a repair
    /// that declassifies writes the call.
    declassify_imported: bool,
    /// The labels the next operation the host is told of sends and answers with, for its
    /// record (§13.4): set just before it is told.
    flowing: (labels::Labels, labels::Labels),
    /// The last operation the host was told of, with labels on, so its record's labels
    /// can be told once they are known: a real path, a redirect's host.
    told: Provenance,
    /// Declared capabilities: name → the operations it authorizes, each with its
    /// parameters after `self`, in order: a name, and the type it declares.
    capabilities: BTreeMap<String, Declared>,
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
    /// Where the program set each budget it metered a capability with, by the
    /// capability metered: a refusal by one names the edit that raises it (§6.3).
    meter_sites: HashMap<usize, MeterSites<'a>>,
    /// The module's functions, compiled, when the run was asked to compile them (M20).
    /// Shared, so compiled code holding it can ask the run for what it does not do.
    compiled: Option<Rc<dyn Compiled>>,
    native_stats: NativeStats,
    /// For each call of compiled code in progress, innermost last: what each expression
    /// it asked the run for came to, in order (M20.6). A call handed back runs again with
    /// these as the answers, so nothing it asked for happens twice.
    asked: Vec<Vec<(Span, Value)>>,
    /// The answers a call handed back is running again with, while any are left.
    replaying: Option<VecDeque<(Span, Value)>>,
    /// Where evaluation went when it left an expression compiled code asked for: the run
    /// goes on with it once the compiled code has unwound.
    left: Option<Flow>,
    /// The expressions compiled code may ask the run for — every call and function
    /// literal in a body — by where they are.
    sites: HashMap<(u32, u32), &'a Expr>,
    /// Who is acting: the run's principal at the bottom, each enclosing `as` block's
    /// above it, the innermost on top (§9.5).
    acting: Vec<Principal>,
    /// The facts of the run's grants, for its policies, when it is held to any (M29).
    policy_facts: Option<wyrd_check::policy::Facts>,
    /// The principals revoked during this run, by id. A principal derived from any of
    /// them is revoked with it.
    revoked: HashSet<ContentHash>,
    /// The run's actors and their mailboxes (§13.6, M24).
    scheduler: actors::Scheduler,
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
    // It names every field of the interpreter once, which is what makes it long.
    #[allow(clippy::too_many_lines)]
    fn new(module: &'a Module, config: RunConfig, host: &'a mut (dyn Host + Send)) -> Self {
        let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
        let mut fns = HashMap::new();
        let mut enums = HashMap::new();
        let mut structs = HashMap::new();
        let mut field_labels = HashMap::new();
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
                    let labeled: Vec<(&str, labels::Labels)> = fields
                        .iter()
                        .filter(|f| !f.labels.is_empty())
                        .map(|f| {
                            let names = f.labels.iter().map(|l| l.text.as_str());
                            (f.name.text.as_str(), labels::Labels::of(names))
                        })
                        .collect();
                    if !labeled.is_empty() {
                        field_labels.insert(name.text.as_str(), labeled);
                    }
                    let fields = fields.iter().map(|f| f.name.text.as_str()).collect();
                    structs.insert(name.text.as_str(), fields);
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    capabilities.insert(
                        name.text.clone(),
                        operations
                            .iter()
                            .map(|op| {
                                let params = op
                                    .params
                                    .iter()
                                    .filter(|param| param.name.text != "self")
                                    .map(|param| {
                                        (param.name.text.clone(), param.ty.as_ref().map(type_name))
                                    })
                                    .collect();
                                (op.name.text.clone(), params)
                            })
                            .collect(),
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
        let mut sites = HashMap::new();
        if config.compile.is_some() {
            for item in &module.items {
                if let Item::Fn {
                    body: FnBody::Block { block },
                    ..
                } = item
                {
                    block.for_each_expr(&mut |expr| index_sites(expr, &mut sites));
                }
            }
        }
        Self {
            fns,
            enums,
            labels_on: !field_labels.is_empty()
                || !config.grants.declassify.is_empty()
                || config
                    .labels
                    .as_ref()
                    .is_some_and(|rules| !rules.sources.is_empty()),
            field_labels,
            declassify_imported: wyrd_check::imports::Imports::of(module)
                .get("declassify")
                .is_some(),
            held: labels::Held::default(),
            flowing: Default::default(),
            told: Provenance::default(),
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
            meter_sites: HashMap::new(),
            compiled: None,
            native_stats: NativeStats::default(),
            asked: Vec::new(),
            replaying: None,
            left: None,
            sites,
            acting: vec![config.principal.clone()],
            policy_facts: config
                .policies
                .as_ref()
                .map(|_| policy::grant_facts(&config.grants)),
            revoked: HashSet::new(),
            scheduler: actors::Scheduler::default(),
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
            return Err(fail(
                EvalError::Hole {
                    function: Some(name.to_string()),
                },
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
        let replaying = self.replaying.is_some();
        if let Some(outcome) = self.native_call(name, &args) {
            self.depth -= 1;
            return outcome;
        }
        // A call compiled code handed back after asking the run for something runs again
        // here, answered from the record of what it asked (M20.6).
        let again = !replaying && self.replaying.is_some();
        // A function body sees its parameters and the globals, never the caller's
        // locals: swap in a fresh environment for the duration of the call.
        let frame: Scope = sig
            .params
            .iter()
            .map(|p| p.name.text.clone())
            .zip(args)
            .collect();
        let name: Arc<str> = Arc::from(name);
        // What runs again was said to have run the first time.
        if self.replaying.is_none() {
            self.ran.insert(Arc::clone(&name));
        }
        self.calls.push(name);
        let saved_env = std::mem::replace(&mut self.env, vec![frame]);
        let saved_resumes = std::mem::take(&mut self.resume_stack);
        let result = self.eval_block(block);
        self.resume_stack = saved_resumes;
        self.env = saved_env;
        self.calls.pop();
        self.depth -= 1;
        if again && self.replaying.take().is_some() {
            return Err(other(
                "running a call again asked for less than its compiled code did",
                span,
            ));
        }
        match result {
            Ok(value) | Err(Flow::Return(value)) => Ok(value),
            Err(Flow::Break | Flow::Continue) => Err(other(
                "`break` / `continue` escaped the function it appears in",
                span,
            )),
            Err(flow) => Err(flow),
        }
    }

    /// A call of a function compiled to native code, in place of interpreting it
    /// (M20, M20.5): `None` when it was not compiled, or the compiled code hands it back
    /// to be interpreted — an argument it does not take, or a failure only the
    /// interpreter reports in full — and the interpreter then runs it as it runs any
    /// call. Compiled code performs no effects, so nothing it does reaches the broker or
    /// the host, and nothing happens twice. Its steps are charged to the run's budget,
    /// and the functions it ran are added to what the next interaction says ran.
    fn native_call(&mut self, name: &str, args: &[Value]) -> Option<Flowing> {
        // Compiled code builds values without labels, so a run that carries them does
        // not call it (M31).
        if self.labels_on {
            return None;
        }
        // While a call handed back runs again, what its compiled code asked for is
        // answered from the record, so nothing runs as compiled code until those answers
        // are spent.
        if self.replaying.is_some() {
            return None;
        }
        let compiled = Rc::clone(self.compiled.as_ref()?);
        if !compiled.has(name) {
            return None;
        }
        let limits = NativeLimits {
            depth: u64::try_from(self.depth).unwrap_or(u64::MAX),
            depth_limit: u64::try_from(self.config.depth_limit).unwrap_or(u64::MAX),
            steps: self.config.step_limit.saturating_sub(self.steps),
        };
        self.asked.push(Vec::new());
        let call = compiled.call(name, args, limits, self);
        let asked = self.asked.pop().unwrap_or_default();
        self.steps = self.steps.saturating_add(call.steps);
        for ran in call.ran {
            self.ran.insert(Arc::from(ran));
        }
        if call.outcome == NativeOutcome::Interpret {
            self.native_stats.handed_back += 1;
        } else {
            self.native_stats.calls += 1;
        }
        match call.outcome {
            NativeOutcome::Value(value) => Some(Ok(value)),
            // The budget the message names is the run's, not what was left of it.
            NativeOutcome::Failed(EvalError::NativeStepLimit(_), at) => Some(Err(fail(
                EvalError::NativeStepLimit(self.config.step_limit),
                at,
            ))),
            NativeOutcome::Failed(error, at) => Some(Err(fail(error, at))),
            // Where evaluation went from inside an expression compiled code asked for:
            // the run goes on with it, as it would have from the interpreted call.
            NativeOutcome::Left => Some(Err(self.left.take().unwrap_or_else(|| {
                other(
                    "compiled code left a call, and nothing said where to",
                    Span::new(0, 0),
                )
            }))),
            // The interpreter runs it, and meets what the compiled code met, reported in
            // full. What the compiled code asked the run for is answered from the record
            // of what it was told, so nothing happens twice.
            NativeOutcome::Interpret => {
                if !asked.is_empty() {
                    self.replaying = Some(asked.into());
                }
                None
            }
        }
    }

    /// What compiled code was told when it asked for `expr`, while a call it handed back
    /// runs again with those answers (M20.6): the expression is not evaluated a second
    /// time, so nothing it did happens twice.
    fn answered(&mut self, expr: &Expr) -> Result<Option<Value>, Flow> {
        let (Expr::Call { span, .. } | Expr::Closure { span, .. }) = expr else {
            return Ok(None);
        };
        if !self
            .compiled
            .as_ref()
            .is_some_and(|compiled| compiled.asks(*span))
        {
            return Ok(None);
        }
        let Some(answers) = self.replaying.as_mut() else {
            return Ok(None);
        };
        match answers.pop_front() {
            Some((at, value)) if at == *span => {
                if answers.is_empty() {
                    self.replaying = None;
                }
                Ok(Some(value))
            }
            _ => Err(other(
                "running a call again parted from what its compiled code asked for",
                *span,
            )),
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
            if self.replaying.is_none() {
                self.ran.insert(owner);
            }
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
        // A function taken with labels gives a result that carries them (M31).
        if let Value::Labeled { labels, value } = callee {
            let (labels, callee) = (labels.clone(), Arc::clone(value));
            return self
                .call_value(&callee, args, span)
                .map(|v| v.labeled(&labels));
        }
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

    /// Arguments that govern a capability, beneath their labels: a narrowing or a budget
    /// is authority, and the labels on what it was made from do not change it (M31).
    fn eval_plain(&mut self, args: &'a [Arg]) -> Result<Vec<Value>, Flow> {
        let values = self.eval_args(args)?;
        Ok(if self.labels_on {
            labels::read(&values).0
        } else {
            values
        })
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
        } else if capability.name == "Model" {
            if self.config.grants.models.is_empty() {
                return Ok(None);
            }
            Some(Limit::Models(self.config.grants.models.clone()))
        } else if capability.name == "Declassify" {
            if self.config.grants.declassify.is_empty() {
                return Ok(None);
            }
            Some(Limit::Labels(self.config.grants.declassify.clone()))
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
        let granted = self.broker.grant(capability.name, limit);
        Ok(Some(Value::Capability {
            name: capability.name.to_string(),
            id: self.narrowed_by_operator(capability.name, granted),
        }))
    }

    /// The capability the operator's narrowing flags leave of a granted one: the same
    /// derivations a program could make, made before the program holds anything, and
    /// marked as the operator's so that a refusal names the flag.
    fn narrowed_by_operator(&mut self, capability: &str, granted: usize) -> usize {
        let grants = &self.config.grants;
        let mut id = granted;
        match capability {
            "Net" => {
                if let Some(methods) = &grants.net_methods {
                    let methods: Vec<String> = methods.iter().cloned().collect();
                    id = self.broker.narrow_methods(id, &methods);
                    self.broker.by_operator(id);
                }
                if let Some(requests) = grants.net_requests {
                    id = self.broker.meter(id, requests);
                    self.broker.by_operator(id);
                }
            }
            "Model" if grants.model_budget.is_set() => {
                let budget = grants.model_budget;
                id = self
                    .broker
                    .meter_spend(id, budget.calls, budget.tokens, budget.nanodollars);
                self.broker.by_operator(id);
            }
            _ => {}
        }
        id
    }

    /// The capability a module declares, as the entry point receives it: minted whole,
    /// then narrowed to what the operator's `<Capability>.<parameter>=<value>` flags
    /// say. A flag naming a parameter no operation has stops the run before it starts.
    fn declared_root(&mut self, name: &str, span: Span) -> Result<usize, Flow> {
        let root = self.broker.root(name);
        let mut id = match self.config.grants.narrowed.get(name).cloned() {
            Some(narrowed) => self.declared_narrowed(name, root, narrowed, span)?,
            None => root,
        };
        // A budget the operator set: at most this many operations, whichever they are.
        if let Some(&uses) = self.config.grants.uses.get(name) {
            id = self.broker.meter(id, uses);
            self.broker.by_operator(id);
        }
        Ok(id)
    }

    /// A declared capability narrowed by the operator's `<Capability>.<parameter>=<value>`
    /// grants, each value read as the kind the parameter takes.
    fn declared_narrowed(
        &mut self,
        name: &str,
        root: usize,
        narrowed: BTreeMap<String, BTreeSet<String>>,
        span: Span,
    ) -> Result<usize, Flow> {
        let operations = self.capabilities.get(name).cloned().unwrap_or_default();
        let parameters: BTreeSet<&str> = operations
            .values()
            .flatten()
            .map(|(parameter, _)| parameter.as_str())
            .collect();
        let mut limits: BTreeMap<String, BTreeSet<Exact>> = BTreeMap::new();
        for (parameter, values) in narrowed {
            let first = values.iter().next().cloned().unwrap_or_default();
            let grant = format!("{name}.{parameter}={first}");
            let Some(declared) = operations
                .values()
                .flatten()
                .find(|(named, _)| *named == parameter)
            else {
                let near = wyrd_check::closest(&parameter, parameters.iter().copied());
                return Err(fail(
                    EvalError::NarrowsNothing {
                        why: format!("no operation of `{name}` takes a `{parameter}`"),
                        fix: near.map(|near| format!("--grant {name}.{near}={first}")),
                        grant,
                    },
                    span,
                ));
            };
            // What kind of value a flag's text is depends on what the parameter takes.
            let allowed = limits.entry(parameter.clone()).or_default();
            for written in values {
                let exact = match declared.1.as_deref() {
                    Some("Int") => written.parse().ok().map(Exact::Int),
                    Some("Bool") => written.parse().ok().map(Exact::Bool),
                    _ => Some(Exact::Str(written.clone())),
                };
                let Some(exact) = exact else {
                    let kind = declared.1.clone().unwrap_or_default();
                    return Err(fail(
                        EvalError::NarrowsNothing {
                            grant: format!("{name}.{parameter}={written}"),
                            why: format!(
                                "`{parameter}` is declared `{kind}`, and `{written}` is not one"
                            ),
                            fix: None,
                        },
                        span,
                    ));
                };
                allowed.insert(exact);
            }
        }
        let id = self.broker.narrow_args(root, limits);
        self.broker.by_operator(id);
        Ok(id)
    }

    /// A capability of this kind that reaches nothing: what an ungranted field of
    /// `RootCaps` holds. Using it is denied, with the grant that was not given.
    fn withheld(&mut self, capability: &'static prelude::Capability) -> Value {
        let nothing = match capability.name {
            "Net" => Limit::Hosts(BTreeSet::new()),
            "Model" => Limit::Models(BTreeSet::new()),
            "Declassify" => Limit::Labels(BTreeSet::new()),
            _ => Limit::Roots(Vec::new()),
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
        // The capabilities the operator narrowed by argument; each has to be one the
        // entry point takes, or the narrowing would be held to nothing.
        let mut narrowed: BTreeSet<String> = self.config.grants.narrowed.keys().cloned().collect();
        narrowed.extend(self.config.grants.uses.keys().cloned());
        for param in &sig.params {
            let type_name = param.ty.as_ref().map(type_name);
            let value = match type_name.as_deref() {
                Some(name) if self.capabilities.contains_key(name) => {
                    narrowed.remove(name);
                    Value::Capability {
                        name: name.to_string(),
                        id: self.declared_root(name, param.span)?,
                    }
                }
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
        if let Some(name) = narrowed.into_iter().next() {
            let grant = self.declared_grant(&name);
            let why = if self.capabilities.contains_key(&name) {
                format!("`{entry}` takes no `{name}`")
            } else {
                format!("this module declares no capability `{name}`")
            };
            return Err(fail(
                EvalError::NarrowsNothing {
                    grant,
                    why,
                    fix: None,
                },
                sig.name.span,
            ));
        }
        Ok(values)
    }

    /// The first of the operator's grants for the declared capability `name`, as written
    /// on the command line: a narrowing, or else a budget.
    fn declared_grant(&self, name: &str) -> String {
        let grants = &self.config.grants;
        match grants.narrowed.get(name).and_then(|n| n.iter().next()) {
            Some((parameter, values)) => format!(
                "{name}.{parameter}={}",
                values.iter().next().cloned().unwrap_or_default()
            ),
            None => format!(
                "{name}.uses={}",
                grants.uses.get(name).copied().unwrap_or(0)
            ),
        }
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
                self.builtin(name, &values, span)
            }
            None => self.call_named(name, values, span),
        }
    }

    /// A prelude function, which reads what it is given: with labels on, it computes on
    /// the values beneath every label, and its result carries them all (M31).
    fn builtin(&self, path: &str, args: &[Value], span: Span) -> Flowing {
        if self.labels_on {
            let (plain, labels) = labels::read(args);
            return Self::call_builtin(path, &plain, span).map(|v| v.labeled(&labels));
        }
        Self::call_builtin(path, args, span)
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
                return self.builtin(&path, &values, span);
            }
        }
        // `xs.push(x)`: a mutating method writes through the variable it is called on.
        if self.mutable_receiver(base, field) {
            let values = self.eval_args(args)?;
            return self.mutate_in_place(base, field, &values, span);
        }
        let held = self.eval(base)?;
        // A capability or a principal is authority, not data: the labels it was taken
        // with do not change what it may do (M31).
        let receiver = held.beneath();
        if let Value::Capability { name, id } = receiver {
            return self.capability_op(name, *id, field, args, span);
        }
        if let Value::Principal { principal } = receiver {
            let values = self.eval_args(args)?;
            let values = if self.labels_on {
                labels::read(&values).0
            } else {
                values
            };
            return self.principal_op(principal, field, &values, span);
        }
        let values = self.eval_args(args)?;
        match self.call_method(&held, field, &values, span) {
            Err(Flow::Fail(failure)) => Err(Flow::Fail(self.method_repair(
                failure,
                base,
                method,
                receiver,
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
            // Another language's method of this name, given what it takes there:
            // Python's `d.get(key, default)` is `get_or`, where the value has one.
            EvalError::Arity { .. } => match repair::by_arity(name, arity)
                .filter(|meant| stdlib::method(receiver, meant).is_some())
            {
                Some(meant) => failure.with_repair(
                    format!("call `{meant}`, which takes {arity}"),
                    method.span,
                    meant,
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
            .and_then(|value| stdlib::method(value.beneath(), name))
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
        let labels_on = self.labels_on;
        let Some(slot) = self.lookup_mut(root) else {
            return Err(fail(EvalError::Unbound(root.to_string()), span));
        };
        let slot = field_slot(slot, &fields).map_err(|e| other(e, span))?;
        let expected = stdlib::method(slot.beneath(), name).map(|m| m.arity);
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
        let mutated = if labels_on {
            labels::mutate(slot, name, args)
        } else {
            stdlib::call_mutating(slot, name, args)
        };
        match mutated {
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

    /// A non-mutating prelude method on a value. With labels on (M31, ADR-0036), one that
    /// reads what it is given computes on the values beneath every label, and its result
    /// carries them all; one that moves values keeps each one's own labels, and adds the
    /// receiver's own and its arguments'.
    fn call_method(&mut self, receiver: &Value, name: &str, args: &[Value], span: Span) -> Flowing {
        let (receiver, own) = receiver.peeled();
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
            return self.higher_order(receiver, &own, name, &args[0], span);
        }
        if self.labels_on {
            return Self::labeled_method(receiver, own, name, args, span);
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

    /// A prelude method on a value beneath its labels (`own`), with labels on.
    fn labeled_method(
        receiver: &Value,
        own: labels::Labels,
        name: &str,
        args: &[Value],
        span: Span,
    ) -> Flowing {
        let (receiver, args, labels) = match labels::treats(receiver, name) {
            labels::Treats::Reads => {
                let mut given = Vec::with_capacity(args.len() + 1);
                given.push(receiver.clone());
                given.extend_from_slice(args);
                let (mut plain, mut labels) = labels::read(&given);
                labels.add(&own);
                let receiver = plain.remove(0);
                (receiver, plain, labels)
            }
            labels::Treats::Moves { kept } => {
                let mut labels = own;
                let mut plain = Vec::with_capacity(args.len());
                for (i, arg) in args.iter().enumerate() {
                    if Some(i) == kept {
                        plain.push(arg.clone());
                    } else {
                        let (arg, by) = arg.clone().into_peeled();
                        labels.add(&by);
                        plain.push(arg);
                    }
                }
                (receiver.clone(), plain, labels)
            }
        };
        match stdlib::call_pure(&receiver, name, &args) {
            Some(result) => result
                .map(|v| v.labeled(&labels))
                .map_err(|e| fail(e, span)),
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
    /// for each item. Each item is taken from the list, so it carries the list's own
    /// labels (`own`); what `f` decided a result by is carried by that result (M31).
    fn higher_order(
        &mut self,
        receiver: &Value,
        own: &labels::Labels,
        name: &str,
        f: &Value,
        span: Span,
    ) -> Flowing {
        let Value::List { items } = receiver else {
            return Err(other(
                format!("`.{name}` is not a method of {}", receiver.type_name()),
                span,
            ));
        };
        if !matches!(f.beneath(), Value::Fn { .. } | Value::Closure { .. }) {
            return Err(other(
                format!("`{name}` needs a function, got {}", f.type_name()),
                span,
            ));
        }
        let taken = |item: &Value| item.clone().labeled(own);
        let mut decided = own.clone();
        match name {
            "map" => {
                let mut out = Vec::with_capacity(items.len());
                for item in items.iter() {
                    out.push(self.call_value(f, vec![taken(item)], span)?);
                }
                Ok(Value::list(out).labeled(own))
            }
            "filter" => {
                let mut out = Vec::new();
                for item in items.iter() {
                    let (keep, by) = self.predicate(f, taken(item), name, span)?;
                    decided.add(&by);
                    if keep {
                        out.push(item.clone());
                    }
                }
                Ok(Value::list(out).labeled(&decided))
            }
            "any" | "all" => {
                let want = name == "any";
                for item in items.iter() {
                    let (holds, by) = self.predicate(f, taken(item), name, span)?;
                    decided.add(&by);
                    if holds == want {
                        return Ok(Value::bool(want).labeled(&decided));
                    }
                }
                Ok(Value::bool(!want).labeled(&decided))
            }
            _ => {
                let mut keyed = Vec::with_capacity(items.len());
                for item in items.iter() {
                    let key = self.call_value(f, vec![taken(item)], span)?;
                    // The order is decided by every key, beneath its labels.
                    let key = if self.labels_on {
                        let (mut plain, by) = labels::read(std::slice::from_ref(&key));
                        decided.add(&by);
                        plain.pop().unwrap_or(key)
                    } else {
                        key
                    };
                    keyed.push((key, item.clone()));
                }
                stdlib::sort_keyed(&mut keyed, |(key, _)| key).map_err(|e| fail(e, span))?;
                Ok(
                    Value::list(keyed.into_iter().map(|(_, item)| item).collect())
                        .labeled(&decided),
                )
            }
        }
    }

    fn predicate(
        &mut self,
        f: &Value,
        item: Value,
        name: &str,
        span: Span,
    ) -> Result<(bool, labels::Labels), Flow> {
        let (decided, labels) = self.call_value(f, vec![item], span)?.into_peeled();
        match decided {
            Value::Bool { value } => Ok((value, labels)),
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
        let is_model = self
            .prelude_capability(cap_name)
            .is_some_and(|c| c.name == "Model");
        let is_declassify = self
            .prelude_capability(cap_name)
            .is_some_and(|c| c.name == "Declassify");
        match op {
            "narrow" if is_declassify => Ok(derived(self.labels_narrowed(id, args, span)?)),
            "narrow" if is_model => Ok(derived(self.model_narrowed(id, args, span)?)),
            "metered" if is_model => Ok(derived(self.model_metered(id, args, span)?)),
            "narrow" if is_fs => {
                let values = self.eval_plain(args)?;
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
            "narrow" => Ok(derived(self.narrowed(cap_name, id, args, span)?)),
            "metered" => {
                let mut budget = 0u64;
                let mut site = None;
                for (arg, value) in args.iter().zip(self.eval_plain(args)?) {
                    if let Value::Int { value } = value {
                        budget = u64::try_from(value).unwrap_or(0);
                        site = Some(BudgetSite {
                            written: &arg.value,
                            given: i128::from(value),
                        });
                    }
                }
                let metered = self.broker.meter(id, budget);
                let sites = MeterSites {
                    uses: site,
                    ..MeterSites::default()
                };
                self.meter_sites.insert(metered, sites);
                Ok(derived(metered))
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

    /// `narrow` on a `Net` or on a capability the module declares. To hosts, as a list:
    /// `net.narrow(hosts: [...])`. For a `Net`, to methods: `net.narrow(methods:
    /// ["GET"])`. For a declared capability, by argument: `issues.narrow(repo:
    /// "satchel/wyrd")` admits only operations given that `repo` — and none that take
    /// no `repo`, since those could not be held to it.
    fn narrowed(
        &mut self,
        cap_name: &str,
        id: usize,
        args: &'a [Arg],
        span: Span,
    ) -> Result<usize, Flow> {
        let values = self.eval_plain(args)?;
        let declared = self.capabilities.get(cap_name);
        let is_net = declared.is_none() && cap_name == "Net";
        // `hosts` keeps its meaning on a declared capability unless one of its
        // operations has a parameter by that name.
        let takes_hosts = declared.is_some_and(|operations| {
            operations
                .values()
                .flatten()
                .any(|(parameter, _)| parameter == "hosts")
        });
        let mut hosts: Option<Vec<String>> = None;
        let mut methods: Option<Vec<String>> = None;
        let mut by_argument: BTreeMap<String, BTreeSet<Exact>> = BTreeMap::new();
        for (arg, value) in args.iter().zip(&values) {
            match arg.name.as_ref().map(|name| name.text.as_str()) {
                Some("methods") if is_net => {
                    let listed: Vec<String> = match value {
                        Value::List { items } => items.iter().map(ToString::to_string).collect(),
                        Value::Str { value } => vec![value.to_string()],
                        _ => {
                            return Err(other(
                                "`narrow(methods: …)` takes the methods to keep: \
                                 `net.narrow(methods: [\"GET\"])`",
                                span,
                            ))
                        }
                    };
                    let kept = methods.get_or_insert_with(Vec::new);
                    for written in listed {
                        let Some(method) = prelude::http_method(&written) else {
                            let known: Vec<&str> =
                                prelude::HTTP_METHODS.iter().map(|(m, _)| *m).collect();
                            return Err(other(
                                format!(
                                    "`{written}` is not a method a `Net` can use (it can use: \
                                     {})",
                                    known.join(", ")
                                ),
                                span,
                            ));
                        };
                        kept.push(method.to_string());
                    }
                }
                // On a declared capability every name but `hosts` is a parameter's. One
                // that no operation has still narrows: to nothing, since no operation
                // could be held to it.
                Some(parameter) if declared.is_some() && (parameter != "hosts" || takes_hosts) => {
                    let allowed = by_argument.entry(parameter.to_string()).or_default();
                    let items: Vec<&Value> = match value {
                        Value::List { items } => items.iter().collect(),
                        one => vec![one],
                    };
                    for item in items {
                        let Given::Value(exact) = given(item) else {
                            return Err(other(
                                format!(
                                    "`narrow({parameter}: …)` takes the value `{parameter}` must \
                                     be given — text, a whole number, or a Bool — or a list of \
                                     them, and {} is none of those",
                                    item.type_name()
                                ),
                                span,
                            ));
                        };
                        allowed.insert(exact);
                    }
                }
                // Anything else is a list of hosts, as it has always been.
                _ => {
                    let kept = hosts.get_or_insert_with(Vec::new);
                    if let Value::List { items } = value {
                        kept.extend(items.iter().map(ToString::to_string));
                    }
                }
            }
        }
        // Narrowing to nothing in particular is narrowing to nothing.
        if hosts.is_none() && methods.is_none() && by_argument.is_empty() {
            hosts = Some(Vec::new());
        }
        let mut id = id;
        if let Some(hosts) = hosts {
            id = self.broker.narrow(id, &hosts);
        }
        if let Some(methods) = methods {
            id = self.broker.narrow_methods(id, &methods);
        }
        if !by_argument.is_empty() {
            id = self.broker.narrow_args(id, by_argument);
        }
        Ok(id)
    }

    /// `d.narrow(labels: [...])`: a `Declassify` that may take off only those of its
    /// labels (M32).
    fn labels_narrowed(&mut self, id: usize, args: &'a [Arg], span: Span) -> Result<usize, Flow> {
        let mut kept = Vec::new();
        for value in self.eval_plain(args)? {
            match value {
                Value::List { items } => kept.extend(items.iter().map(ToString::to_string)),
                Value::Str { value } => kept.push(value.to_string()),
                _ => {
                    return Err(other(
                        "`narrow` on a `Declassify` takes the labels to keep: \
                         `d.narrow(labels: [\"pii\"])`",
                        span,
                    ))
                }
            }
        }
        Ok(self.broker.narrow_labels(id, &kept))
    }

    /// `model.narrow(models: [...])`: a `Model` that may call only those of its models.
    fn model_narrowed(&mut self, id: usize, args: &'a [Arg], span: Span) -> Result<usize, Flow> {
        let mut models = Vec::new();
        for value in self.eval_plain(args)? {
            match value {
                Value::List { items } => {
                    models.extend(items.iter().map(ToString::to_string));
                }
                Value::Str { value } => models.push(value.to_string()),
                _ => {
                    return Err(other(
                        "`narrow` on a `Model` takes the models to keep: \
                         `model.narrow(models: [\"anthropic/claude-haiku-5-5\"])`",
                        span,
                    ))
                }
            }
        }
        Ok(self.broker.narrow_models(id, &models))
    }

    /// `model.metered(calls: n, tokens: n, usd: d)`: a `Model` with budgets, whichever
    /// are named. A budget that is not a positive amount is a budget of nothing.
    fn model_metered(&mut self, id: usize, args: &'a [Arg], span: Span) -> Result<usize, Flow> {
        let values = self.eval_plain(args)?;
        let (mut calls, mut tokens, mut money) = (None, None, None);
        let mut sites = MeterSites::default();
        for (arg, value) in args.iter().zip(&values) {
            let name = arg.name.as_ref().map(|name| name.text.as_str());
            let site = |given: i128| {
                Some(BudgetSite {
                    written: &arg.value,
                    given,
                })
            };
            match (name, value) {
                (Some("calls"), Value::Int { value }) => {
                    calls = Some(u64::try_from(*value).unwrap_or(0));
                    sites.uses = site(i128::from(*value));
                }
                (Some("tokens"), Value::Int { value }) => {
                    tokens = Some(u64::try_from(*value).unwrap_or(0));
                    sites.tokens = site(i128::from(*value));
                }
                (Some("usd"), Value::Int { value }) => {
                    money = Some(
                        u64::try_from(*value)
                            .unwrap_or(0)
                            .saturating_mul(1_000_000_000),
                    );
                    sites.money = site(i128::from(*value) * 1_000_000_000);
                }
                (Some("usd"), Value::Float { value }) => {
                    money = Some(nanodollars(*value));
                    sites.money = site(signed_nanodollars(*value));
                }
                _ => {
                    return Err(other(
                        "`metered` on a `Model` takes budgets by name, any of them: \
                         `model.metered(calls: 20, tokens: 40000, usd: 0.40)`",
                        span,
                    ))
                }
            }
        }
        let metered = self.broker.meter_spend(id, calls, tokens, money);
        self.meter_sites.insert(metered, sites);
        Ok(metered)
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
        let target = match self.eval(principal)?.into_peeled().0 {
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
        let outcome = self.broker.authorize(id, access);
        outcome.map_err(|denial| self.refused(&denial, span))
    }

    /// A refusal by the broker, as the failure that stops the run. Where the budget
    /// that refused is one the program set itself, the failure carries the edit that
    /// raises it to the least that admits what was refused (§6.3): one more use, or
    /// what the call could take beyond what was left. A budget the operator set is
    /// theirs to raise, and the refusal names the flag instead.
    fn refused(&self, denial: &broker::Denial, span: Span) -> Flow {
        let failure = refusal(denial, span);
        match self.raised_budget(denial) {
            Some(raise) => Flow::Fail(failure.with_repair(
                raise.description,
                raise.written.span(),
                raise.replacement,
            )),
            None => Flow::Fail(failure),
        }
    }

    /// The edit that raises the program's own budget a refusal names, if it is one.
    fn raised_budget(&self, denial: &broker::Denial) -> Option<RaisedBudget<'a>> {
        let (at, granted) = match denial {
            broker::Denial::BudgetExhausted { at, granted, .. }
            | broker::Denial::OverBudget { at, granted, .. } => (*at, *granted),
            _ => return None,
        };
        if granted {
            return None;
        }
        let sites = self.meter_sites.get(&at)?;
        let had = self.broker.metered_with(at);
        let count = |n: i128| n.to_string();
        match denial {
            broker::Denial::BudgetExhausted { .. } => {
                let site = sites.uses?;
                let had = had.uses?;
                let raised = had.checked_add(1)?;
                Some(RaisedBudget {
                    description: format!(
                        "raise the budget this program set from {had} to {raised}, the least \
                         that allows this use"
                    ),
                    written: site.written,
                    replacement: site.raised_to(raised, &count),
                })
            }
            broker::Denial::OverBudget {
                money, needs, left, ..
            } => {
                let short = needs.checked_sub(*left)?;
                let (site, had, text): (BudgetSite<'a>, u64, &dyn Fn(i128) -> String) = if *money {
                    (sites.money?, had.nanodollars?, &dollars_written)
                } else {
                    (sites.tokens?, had.tokens?, &count)
                };
                let raised = had.checked_add(short)?;
                let (from, to) = if *money {
                    (
                        crate::host::dollars(had),
                        crate::host::dollars(raised.saturating_add(999)),
                    )
                } else {
                    (format!("{had} tokens"), format!("{raised} tokens"))
                };
                Some(RaisedBudget {
                    description: format!(
                        "raise the budget this program set from {from} to {to}, the least \
                         that covers this call"
                    ),
                    written: site.written,
                    replacement: site.raised_to(raised, text),
                })
            }
            _ => None,
        }
    }

    /// Ask the broker without spending budget: the check made before anything
    /// preliminary is done on an operation's behalf.
    fn check(&self, id: usize, access: Access, span: Span) -> Result<(), Flow> {
        self.broker
            .check(id, access)
            .map_err(|denial| denied(&denial, span))
    }

    fn unknown_operation(cap_name: &str, op: &str, span: Span) -> Flow {
        let denial = broker::Denial::UnknownOperation {
            name: cap_name.to_string(),
            operation: op.to_string(),
        };
        denied(&denial, span)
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
                    limit: None,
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
        let (labels_in, labels_out) = std::mem::take(&mut self.flowing);
        let told = Provenance {
            operation: operation.to_string(),
            target: target.to_string(),
            authority,
            principal: acting.to_string(),
            actor: self
                .scheduler
                .acting_actor()
                .map_or_else(String::new, ToString::to_string),
            calls: self.calls.iter().map(ToString::to_string).collect(),
            ran: std::mem::take(&mut self.ran)
                .into_iter()
                .map(|name| name.to_string())
                .collect(),
            labels_in: labels_in.names(),
            labels_out: labels_out.names(),
        };
        self.host.provenance(&told);
        if self.labels_on {
            self.told = told;
        }
        Ok(())
    }

    /// Tell the host again of the operation it was last told of, now that the labels it
    /// sends and answers with are known, so its record carries them (§13.4, M31).
    fn retell(&mut self, labels_in: &labels::Labels, labels_out: &labels::Labels) {
        let (labels_in, labels_out) = (labels_in.names(), labels_out.names());
        if self.told.labels_in != labels_in || self.told.labels_out != labels_out {
            self.told.labels_in = labels_in;
            self.told.labels_out = labels_out;
            let told = self.told.clone();
            self.host.provenance(&told);
        }
    }

    /// Resolve where each path the operator's labels and clearances name really is, so
    /// they are held to real paths, as grants are (M31), and with them each path a
    /// policy's flow rule excepts (M34). Nothing is resolved for a run whose values
    /// cannot carry labels.
    fn hold_labels(&mut self, span: Span) -> Result<(), Flow> {
        if !self.labels_on {
            return Ok(());
        }
        let policies = self.config.policies.clone();
        let excepted = policies
            .as_ref()
            .map(|held| held.flow_paths())
            .unwrap_or_default();
        if self.config.labels.is_none() && excepted.is_empty() {
            return Ok(());
        }
        let rules = self.config.labels.clone().unwrap_or_default();
        let named = rules.paths();
        // In order, once each: a run no flow rule excepts a path for resolves what it
        // did before there were flow rules, so its record is the same.
        let mut paths: Vec<&str> = named.iter().chain(&excepted).copied().collect();
        paths.sort_unstable();
        paths.dedup();
        let mut roots = Vec::new();
        for path in paths {
            self.tell("labels", path, None, span)?;
            let resolved = self.host.fs_resolve(path);
            self.halt_check(span)?;
            let real = resolved.map_err(|why| {
                let whose = if named.contains(&path) {
                    "a label or a clearance names"
                } else {
                    "a policy's flow rule excepts"
                };
                other(
                    format!("the path `{path}` {whose} cannot be used: {why}"),
                    span,
                )
            })?;
            roots.push((path.to_string(), real));
        }
        self.held = labels::Held::new(rules, roots);
        Ok(())
    }

    /// What an operation's answer carries, with labels on: what it was sent, and the
    /// labels the operator put on where it answers from. Its record says so (M31).
    fn answering(&mut self, here: labels::Here<'_>, sent: &labels::Labels) -> labels::Labels {
        if !self.labels_on {
            return labels::Labels::default();
        }
        let answering = sent.join(&self.held.of_source(here));
        self.retell(sent, &answering);
        answering
    }

    /// A request to `host`, with labels on: held to the clearances for the host, and
    /// what its answer carries (M31). A redirect's request is held again.
    fn hop(
        &mut self,
        path: &str,
        host: &str,
        sent: &labels::Labels,
        span: Span,
    ) -> Result<labels::Labels, Flow> {
        if self.labels_on {
            let here = labels::Here::Net(host);
            self.flow(path, here, &format!("net:{host}"), sent, span)?;
            return Ok(self.answering(here, sent));
        }
        Ok(labels::Labels::default())
    }

    /// `env.get(name)`. The program's environment is what the operator named for this
    /// run, and nothing else: a variable they did not name does not exist (§13.8). What a
    /// variable holds carries the labels the operator put on it, and those of the name
    /// it was asked by (M31).
    fn env_get(&mut self, name: &str, sent: &labels::Labels, span: Span) -> Flowing {
        let labels = if self.labels_on {
            sent.join(&self.held.of_source(labels::Here::Env(name)))
        } else {
            labels::Labels::default()
        };
        let value = match self.config.env.get(name) {
            Some(Some(value)) => Some(value.clone()),
            Some(None) => {
                let name = name.to_string();
                self.flowing = (sent.clone(), labels.clone());
                self.tell("env.get", &name, None, span)?;
                let value = self.host.env(&name);
                self.halt_check(span)?;
                value
            }
            None => None,
        };
        Ok(Value::option(value.map(Value::str)).labeled(&labels))
    }

    /// Hold what an operation sends to the clearances for where it goes (M31): each
    /// label it carries has to be cleared for `here`, or the run stops before anything
    /// is sent. `place` is where that is, as a `--clear` names it. A policy's flow rules
    /// are asked first (M34): what one denies, no clearance lets go.
    fn flow(
        &self,
        operation: &str,
        here: labels::Here<'_>,
        place: &str,
        sent: &labels::Labels,
        span: Span,
    ) -> Result<(), Flow> {
        self.within_flows(operation, here, place, sent, span)?;
        let labels = self.held.uncleared(sent, here);
        if labels.is_empty() {
            return Ok(());
        }
        Err(fail(
            EvalError::FlowRefused(Box::new(value::FlowRefusal {
                operation: operation.to_string(),
                labels,
                place: place.to_string(),
            })),
            span,
        ))
    }

    /// Stop the run if a policy's flow rule denies sending what carries `sent` to
    /// `here`, as the principal acting now: the run's own, or an `as` block's (M34,
    /// ADR-0043). A rule excepts a place as a clearance clears one: by the real path, the
    /// host, or the model. It is asked before the clearances, so a refusal for want of
    /// a clearance never offers a flag that a policy would then refuse.
    fn within_flows(
        &self,
        operation: &str,
        here: labels::Here<'_>,
        place: &str,
        sent: &labels::Labels,
        span: Span,
    ) -> Result<(), Flow> {
        let (Some(policies), Some(granted)) = (&self.config.policies, &self.policy_facts) else {
            return Ok(());
        };
        let (Some(kind), false) = (here.sink(), sent.is_empty()) else {
            return Ok(());
        };
        if !policies.denies_flows() {
            return Ok(());
        }
        let carried: Vec<&str> = sent.iter().collect();
        let mut facts = granted.clone();
        policy::add_acting(self.acting(), &mut facts);
        let excepted = |place: &labels::Place| self.held.at(place, here);
        let Some(denied) = policies.refuse_flow(&carried, kind, &excepted, &facts) else {
            return Ok(());
        };
        Err(fail(
            EvalError::FlowDenied(Box::new(value::FlowDenial {
                operation: operation.to_string(),
                labels: denied.labels,
                place: place.to_string(),
                policy: denied.refusal.policy,
                hash: denied.refusal.hash,
                rule: denied.refusal.rule,
                principal: self.acting().to_string(),
            })),
            span,
        ))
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
        self.within_row(effect, span)?;
        self.performances += 1;
        Ok(())
    }

    /// Stop the run unless `effect` is in the entry point's row, and no policy denies it.
    fn within_row(&self, effect: &str, span: Span) -> Result<(), Flow> {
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
        self.within_policy(effect, span)
    }

    /// Stop the run if a policy denies `effect` to the principal acting now (M29): the
    /// run's own, or an `as` block's.
    fn within_policy(&self, effect: &str, span: Span) -> Result<(), Flow> {
        let (Some(policies), Some(granted)) = (&self.config.policies, &self.policy_facts) else {
            return Ok(());
        };
        let mut facts = granted.clone();
        policy::add_acting(self.acting(), &mut facts);
        match policies.refuse_effect(effect, &facts) {
            None => Ok(()),
            Some(refusal) => Err(fail(
                EvalError::PolicyRefused(Box::new(value::PolicyRefusal {
                    policy: refusal.policy,
                    hash: refusal.hash.chars().take(12).collect(),
                    rule: refusal.rule,
                    effect: effect.to_string(),
                    principal: self.acting().to_string(),
                })),
                span,
            )),
        }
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
        let Some(parameters) = self
            .capabilities
            .get(cap_name)
            .and_then(|operations| operations.get(op))
            .cloned()
        else {
            return Err(Self::unknown_operation(cap_name, op, span));
        };
        let values = self.eval_args(args)?;
        // The broker judges what an operation is given beneath its labels; a handler is
        // given the values themselves (M31).
        let read = self.labels_on.then(|| labels::read(&values).0);
        let world: &[Value] = read.as_deref().unwrap_or(&values);
        if self.broker.narrowed_by_argument(id) {
            // The broker judges an argument by its parameter's name, and a handler's
            // arm receives arguments by position. Each has to be in its parameter's
            // place for the two to be judging the same value.
            for (index, arg) in args.iter().enumerate() {
                let Some(name) = &arg.name else { continue };
                if parameters.get(index).map(|(parameter, _)| parameter) != Some(&name.text) {
                    let place = match parameters.get(index) {
                        Some((parameter, _)) => format!("in the place of `{parameter}`"),
                        None => "after its last parameter".to_string(),
                    };
                    let denial = broker::Denial::ArgOutOfPlace {
                        name: cap_name.to_string(),
                        operation: op.to_string(),
                        argument: name.text.clone(),
                        place,
                    };
                    return Err(denied(&denial, span));
                }
            }
            let passed: Vec<(&str, Given)> = parameters
                .iter()
                .enumerate()
                .map(|(index, (parameter, _))| {
                    (
                        parameter.as_str(),
                        world.get(index).map_or(Given::Nothing, given),
                    )
                })
                .collect();
            self.check(
                id,
                Access::Args {
                    operation: op,
                    given: &passed,
                },
                span,
            )?;
        }
        // The target host, where the operation names one — the point at which a
        // narrowed capability actually bites.
        let host = world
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
        if capability.name == "Declassify" {
            return self.declassify_op(id, operation, &path, values, span);
        }
        // What each argument carries, kept for a refusal: the edit that would let the
        // flow go names the argument that carried the label (M32).
        let carried: Option<Vec<labels::Labels>> = self
            .labels_on
            .then(|| values.iter().map(labels::within).collect());
        let sent = Sent::new(values, self.labels_on);
        let outcome = match capability.name {
            "Fs" => self.fs_op(id, operation, &path, sent, span),
            "Model" => self.model_op(id, operation, &path, args, sent, span),
            _ => self.net_op(id, operation, &path, sent, span),
        };
        match (outcome, carried) {
            (Err(Flow::Fail(failure)), Some(carried)) => {
                Err(Flow::Fail(self.or_declassified(failure, args, &carried)))
            }
            (outcome, _) => outcome,
        }
    }

    /// A refused flow's second repair (M32, ADR-0041). The first is the operator's
    /// `--clear`, which the failure already names. Where the code at the sink holds a
    /// `Declassify` that covers what was refused, there is an edit to the program too:
    /// the first argument carrying a label nothing clears, declassified there to the
    /// labels that are cleared, with a hole where the reason goes. The reason is the
    /// author's to give, and a run that reaches the hole stops.
    ///
    /// For a flow a policy's rule denies (M34, ADR-0043) no flag lets the data go, so
    /// this edit is the only repair there is: the labels the rule denies, taken off the
    /// first argument that carried one. Where a policy denies declassifying to the
    /// principal acting, the edit would only be refused in its turn, and none is offered.
    fn or_declassified(
        &self,
        failure: RuntimeError,
        args: &'a [Arg],
        carried: &[labels::Labels],
    ) -> RuntimeError {
        let stopped: &[String] = match &failure.error {
            EvalError::FlowRefused(refusal) => &refusal.labels,
            EvalError::FlowDenied(denial) => &denial.labels,
            _ => return failure,
        };
        if failure.repair.is_some() || self.within_policy("declassify", failure.span).is_err() {
            return failure;
        }
        let refused = |label: &str| stopped.iter().any(|named| named == label);
        let Some((arg, labels)) = args
            .iter()
            .zip(carried)
            .find(|(_, labels)| labels.iter().any(refused))
        else {
            return failure;
        };
        let off: Vec<String> = labels
            .iter()
            .filter(|label| refused(label))
            .map(str::to_string)
            .collect();
        let Some(holder) = self.held_declassify(&off) else {
            return failure;
        };
        let kept: Vec<&str> = labels.iter().filter(|label| !refused(label)).collect();
        let (value, keep) = (
            wyrd_syntax::format::format_expression(&arg.value, 0),
            format!("{{{}}}", kept.join(", ")),
        );
        // By the name the module imports it under, or else as the operation, which
        // needs no import.
        let call = if self.declassify_imported && self.lookup("declassify").is_none() {
            format!("declassify({value}, to: {keep}, using: {holder}, reason: ???)")
        } else {
            format!("{holder}.declassify({value}, {keep}, ???)")
        };
        let description = format!(
            "declassify it there, by the `Declassify` this code holds, and state why: `{call}`"
        );
        failure.with_repair(description, arg.value.span(), call)
    }

    /// A `Declassify` the code running now can name that covers `off`: a local holding
    /// one, or a field of a local record (`root.declassify`). The nearest scope first,
    /// and names in order, so the same run names the same one.
    fn held_declassify(&self, off: &[String]) -> Option<String> {
        self.prelude_capability("Declassify")?;
        let covers = |value: &Value| match value.beneath() {
            Value::Capability { name, id } if name == "Declassify" => self
                .broker
                .check(*id, Access::Declassify { labels: off })
                .is_ok(),
            _ => false,
        };
        let mut hidden: HashSet<&str> = HashSet::new();
        for scope in self.env.iter().rev() {
            let mut names: Vec<&String> = scope.keys().collect();
            names.sort();
            for name in &names {
                if hidden.contains(name.as_str()) {
                    continue;
                }
                let value = &scope[*name];
                if covers(value) {
                    return Some((*name).clone());
                }
                if let Value::Record { fields, .. } = value.beneath() {
                    if let Some((field, _)) = fields.iter().find(|(_, held)| covers(held)) {
                        return Some(format!("{name}.{field}"));
                    }
                }
            }
            hidden.extend(names.iter().map(|name| name.as_str()));
        }
        None
    }

    /// A declassification (§11.3, M32, ADR-0041): `d.declassify(value, to, reason)`,
    /// which is what `declassify(value, to: {…}, using: d, reason: "…")` elaborates to.
    /// The result is the value with every label taken off it, wherever in it one was,
    /// and the labels in `to` put on it whole.
    ///
    /// What is taken off is every label the value carried that `to` does not keep, and
    /// the capability has to cover each: the operator's grant, and every narrowing
    /// since. Putting a label on needs no authority. The reason is text, not empty, and
    /// carries no label, since the record holds it in the clear. The act is then told to
    /// the host, which writes it down before the result can go anywhere.
    fn declassify_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        values: Vec<Value>,
        span: Span,
    ) -> Flowing {
        let refuse = |why: String| fail(EvalError::DeclassifyRefused(why), span);
        let Ok([value, to, reason]) = <[Value; 3]>::try_from(values) else {
            return Err(other(
                format!("`{path}` takes a value, the labels it keeps, and a reason"),
                span,
            ));
        };
        // Which labels the result keeps says what the capability is asked for: like a
        // narrowing, it is read beneath whatever labels it was made from.
        let keep = match labels::read(std::slice::from_ref(&to)).0.pop() {
            Some(Value::List { items }) => {
                let mut names = Vec::with_capacity(items.len());
                for item in items.iter() {
                    match item.as_str() {
                        Some(name) if labels::is_label(name) => names.push(name.to_string()),
                        _ => {
                            return Err(refuse(format!(
                                "`{item}` is not a label: the labels a declassification keeps \
                                 are names, written `{{internal}}`"
                            )))
                        }
                    }
                }
                labels::Labels::of(names)
            }
            _ => {
                return Err(refuse(format!(
                    "the labels a declassification keeps are a list of names, written \
                     `{{internal}}`, and it was given {}",
                    to.beneath().type_name()
                )))
            }
        };
        let stated = match reason.beneath() {
            Value::Str { value } if !value.trim().is_empty() => value.to_string(),
            Value::Str { .. } => {
                return Err(refuse(
                    "a declassification states its reason, and this one is empty".to_string(),
                ))
            }
            given => {
                return Err(refuse(format!(
                    "a declassification's reason is text, and it was given {}",
                    given.type_name()
                )))
            }
        };
        let on_reason = labels::within(&reason);
        if !on_reason.is_empty() {
            return Err(refuse(format!(
                "the reason carries {on_reason}, and a reason is written down in the clear: \
                 state it without the data it is about"
            )));
        }
        let carried = labels::within(&value);
        let removed: Vec<String> = carried
            .iter()
            .filter(|label| !keep.contains(label))
            .map(str::to_string)
            .collect();
        self.authorize(id, Access::Declassify { labels: &removed }, span)?;
        if self.has_handler(path) {
            return self.perform(path, vec![value, to, reason], span);
        }
        self.reach(operation.effect, span)?;
        self.tell(path, "", Some(id), span)?;
        let shown = serde_json::to_string(&value).map_err(|why| {
            other(
                format!("the value declassified could not be written down: {why}"),
                span,
            )
        })?;
        self.host.declassify(&Declassification {
            removed,
            to: keep.names(),
            reason: stated,
            value: shown,
        });
        // A run whose record cannot take the act does not go on with what it released.
        self.halt_check(span)?;
        let plain = labels::read(std::slice::from_ref(&value)).0.pop();
        Ok(plain.unwrap_or(value).labeled(&keep))
    }

    /// A call to a model. The broker has to admit the model, and every budget of
    /// tokens and of money on the capability's chain has to cover the most the call
    /// could take, before anything is asked; afterwards each is charged what the
    /// service says the call used. A handler may answer in the model's place.
    ///
    /// The most a call could take is reckoned as its prompt at a token a byte, a few
    /// more for what frames it, and all of the output it allows; a call that might pass
    /// a budget by that reckoning is refused instead. It is an upper bound for a
    /// service whose tokens are each at least a byte and which holds an answer to its
    /// limit. What is charged afterwards is the service's own count.
    fn model_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        args: &'a [Arg],
        sent: Sent,
        span: Span,
    ) -> Flowing {
        let Asked {
            text,
            shape,
            system,
            max_tokens,
        } = asked(operation.name == "extract", path, args, sent.world(), span)?;

        // Which model: the one every limit on the chain names. The program chooses by
        // narrowing and the operator by granting, never an argument of the call.
        let model = self
            .broker
            .model_for(id)
            .map_err(|denial| denied(&denial, span))?;
        let Some((provider, name)) = model.split_once('/') else {
            return Err(other(
                format!("`{model}` is not a model: one is written provider/id"),
                span,
            ));
        };
        let Some(endpoint) = self.config.grants.model_endpoint(provider) else {
            return Err(other(
                format!("no endpoint is known for the provider `{provider}`"),
                span,
            ));
        };
        let price = self.config.grants.prices.get(&model).copied();
        let bytes = system.as_ref().map_or(0, String::len) + text.len();
        let most_in = u64::try_from(bytes)
            .unwrap_or(u64::MAX)
            .saturating_add(MODEL_FRAMING_TOKENS);
        let most = most_in.saturating_add(max_tokens);
        let most_cost = price.map(|price| price.of(most_in, max_tokens));
        let admitted = self.broker.admit(id, &model, most, most_cost);
        admitted.map_err(|denial| self.refused(&denial, span))?;
        self.authorize(id, Access::Model { id: &model }, span)?;
        if self.has_handler(path) {
            return self.perform(path, sent.values, span);
        }
        self.reach(operation.effect, span)?;
        // A model is sent what it is asked, so that is held to the clearances for it;
        // what it answers can hold what it was sent, and carries those labels too (M31).
        let labels = sent.labels();
        let here = labels::Here::Model(&model);
        if self.labels_on {
            self.flow(path, here, &format!("model:{model}"), &labels, span)?;
        }
        self.tell(path, &model, Some(id), span)?;
        let answering = self.answering(here, &labels);
        let call = ModelCall {
            provider: provider.to_string(),
            model: name.to_string(),
            endpoint,
            system,
            prompt: text,
            max_tokens,
            price,
        };
        let answered = self.host.model(&call);
        self.halt_check(span)?;
        let answer = match answered {
            Ok(answer) => answer,
            Err(why) => return Ok(as_result(Err(why)).labeled(&answering)),
        };
        // What the service says the call used, whatever became of the answer.
        self.broker.charge(
            id,
            answer.input_tokens.saturating_add(answer.output_tokens),
            price.map(|price| price.of(answer.input_tokens, answer.output_tokens)),
        );
        let outcome = match answer.stop.as_str() {
            "end" => match &shape {
                Some(shape) => extract::read(&answer.text, shape),
                None => Ok(Value::str(answer.text)),
            },
            "max_tokens" => Err(format!(
                "the answer was cut off at its limit of {max_tokens} output tokens"
            )),
            "refusal" => Err("the model declined to answer".to_string()),
            other => Err(format!(
                "the model stopped at `{other}` before finishing its answer"
            )),
        };
        Ok(as_result(outcome).labeled(&answering))
    }

    fn fs_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        sent: Sent,
        span: Span,
    ) -> Flowing {
        let given = sent.world();
        let Some(written) = given.first().and_then(Value::as_str).map(str::to_string) else {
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
            return self.perform(path, sent.values, span);
        }
        // A write is held to the clearances for where it really goes; what a read, a
        // listing, or a look answers carries the labels the operator put on that place,
        // and the path's (M31).
        let labels = sent.labels();
        let here = labels::Here::Fs(&real);
        let answering = if self.labels_on && write {
            self.flow(path, here, &format!("fs:{written}"), &labels, span)?;
            self.retell(&labels, &labels::Labels::default());
            labels::Labels::default()
        } else {
            self.answering(here, &labels)
        };
        if operation.name == "exists" {
            let there = self.host.fs_exists(&real);
            self.halt_check(span)?;
            return Ok(Value::bool(there).labeled(&answering));
        }
        let given = sent.world();
        let outcome = match operation.name {
            "read" => self.host.fs_read(&real).map(Value::str),
            "write" => {
                let Some(text) = given.get(1).and_then(Value::as_str) else {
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
        Ok(as_result(outcome).labeled(&answering))
    }

    fn net_op(
        &mut self,
        id: usize,
        operation: &'static prelude::CapabilityOperation,
        path: &str,
        sent: Sent,
        span: Span,
    ) -> Flowing {
        // The method is the operation's: `get` makes a GET, and so on.
        let Some(&(mut method, _)) = prelude::HTTP_METHODS
            .iter()
            .find(|(_, name)| *name == operation.name)
        else {
            return Err(Self::unknown_operation("Net", operation.name, span));
        };
        let sends = matches!(method, "POST" | "PUT" | "PATCH");
        let labels = sent.labels();
        let given = sent.world();
        let Some(text) = given.first().and_then(Value::as_str) else {
            return Err(other(format!("`{path}` takes a URL as text"), span));
        };
        let text = text.to_string();
        let mut url = match Url::parse(&text) {
            Ok(url) => url,
            Err(why) => {
                return Ok(
                    as_result(Err(format!("`{text}` is not a usable URL: {why}"))).labeled(&labels),
                )
            }
        };
        let (mut body, as_json) = if sends {
            let (body, as_json) = body_of(path, given.get(1), span)?;
            (Some(body), as_json)
        } else {
            (None, false)
        };
        let mut headers = match headers_of(path, given.get(if sends { 2 } else { 1 }), span)? {
            Ok(headers) => headers,
            Err(problem) => return Ok(as_result(Err(problem))),
        };
        let named_type = headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        if as_json && !named_type {
            headers.push(("content-type".to_string(), "application/json".to_string()));
        }

        // The first hop is authorized before a handler may answer in the host's place:
        // what kind of request it is, and then where it goes.
        self.check(id, Access::Method { method }, span)?;
        let first = Access::Host {
            host: &url.host,
            port: Some(url.port),
        };
        self.authorize(id, first, span)?;
        if self.has_handler(path) {
            return self.perform(path, sent.values, span);
        }
        self.tell(path, &text, Some(id), span)?;
        for hop in 0..=MAX_REDIRECTS {
            if hop > 0 {
                // A redirect is a new request to wherever it points, so it is
                // authorized like one: a granted host cannot bounce a request to a
                // host that was not granted, nor turn it into a kind of request the
                // capability may not make.
                self.check(id, Access::Method { method }, span)?;
                let next = Access::Host {
                    host: &url.host,
                    port: Some(url.port),
                };
                self.authorize(id, next, span)?;
            }
            self.reach(operation.effect, span)?;
            // Each request is held to the clearances for the host it goes to, a
            // redirect's as well. What a host answers can hold what it was sent, and
            // carries those labels besides the ones the operator put on it (M31).
            let answering = self.hop(path, &url.host, &labels, span)?;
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
                Err(why) => return Ok(as_result(Err(why)).labeled(&answering)),
            };
            let location = matches!(response.status, 301 | 302 | 303 | 307 | 308)
                .then(|| response.header("location").map(str::to_string))
                .flatten();
            let Some(location) = location else {
                return Ok(as_result(Ok(response_value(response))).labeled(&answering));
            };
            let next = match url.join(&location) {
                Ok(next) => next,
                Err(why) => {
                    let message =
                        format!("redirected to `{location}`, which cannot be followed: {why}");
                    return Ok(as_result(Err(message)).labeled(&answering));
                }
            };
            // 303 always, and 301 / 302 after a POST, continue as a GET without the
            // body, as every client does; 307 and 308, and 301 / 302 after any other
            // method, repeat the request as it was.
            if response.status == 303 || (method == "POST" && response.status < 303) {
                method = "GET";
                body = None;
                if as_json && !named_type {
                    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
                }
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
        if let Some(op) = effects::lookup(path) {
            self.within_policy(op.effect, span)?;
        }
        // An ambient operation is given its arguments beneath their labels, and what it
        // gives back carries them (M31). An actor's operations move a message and a state
        // as they are.
        let read = (self.labels_on && !path.starts_with("Actor.")).then(|| labels::read(args));
        let (args, sent) = match &read {
            Some((plain, sent)) => (plain.as_slice(), sent.clone()),
            None => (args, labels::Labels::default()),
        };
        let answered = match path {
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
            "env.get" => {
                let name = args.first().and_then(Value::as_str).unwrap_or_default();
                self.env_get(name, &sent, span)
            }
            "io.print" => {
                let line = args.first().map_or(String::new(), ToString::to_string);
                self.output.push(line);
                Ok(Value::Unit)
            }
            // The run's actors (M24): the scheduler is Weft's, as the clock is.
            "Actor.spawn" | "Actor.send" | "Actor.run" | "Actor.state" | "Actor.status" => {
                self.actor_op(path, args, span)
            }
            "Supervisor.backoff" => match actors::supervisor(path, args) {
                Some(made) => made.map_err(|e| fail(e, span)),
                None => Err(fail(
                    EvalError::Arity {
                        name: path.to_string(),
                        expected: 2,
                        got: args.len(),
                    },
                    span,
                )),
            },
            _ => Err(fail(EvalError::UnhandledEffect(path.to_string()), span)),
        };
        answered.map(|value| match value {
            Value::Unit => value,
            value => value.labeled(&sent),
        })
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
        let labels_on = self.labels_on;
        // A field declared with labels adds them to what is stored in it (M31).
        let declared = if labels_on {
            self.declared_at(root, &fields)
        } else {
            None
        };
        let Some(slot) = self.lookup_mut(root) else {
            return Err(fail(EvalError::Unbound(root.to_string()), span));
        };
        let slot = field_slot(slot, &fields).map_err(|e| other(e, span))?;
        let updated = match op {
            AssignOp::Set => value,
            AssignOp::Add | AssignOp::Sub if labels_on => {
                let bin = if op == AssignOp::Add {
                    BinOp::Add
                } else {
                    BinOp::Sub
                };
                let (current, given, labels) =
                    labels::operands(op == AssignOp::Add, slot.clone(), value);
                ops::compound(bin, &current, &given)
                    .map(|v| v.labeled(&labels))
                    .map_err(|e| fail(e, span))?
            }
            AssignOp::Add => ops::compound(BinOp::Add, slot, &value).map_err(|e| fail(e, span))?,
            AssignOp::Sub => ops::compound(BinOp::Sub, slot, &value).map_err(|e| fail(e, span))?,
        };
        *slot = match declared {
            Some(labels) => updated.labeled(&labels),
            None => updated,
        };
        Ok(())
    }

    /// The labels a struct field declares, where it declares any (M31). A module that
    /// declares none is not looked up at all.
    fn declared_labels(&self, record: &str, field: &str) -> Option<&labels::Labels> {
        if self.field_labels.is_empty() {
            return None;
        }
        self.field_labels
            .get(record)?
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, labels)| labels)
    }

    /// The labels declared by the field `root.fields` names, where it is a field of a
    /// struct that declares any.
    fn declared_at(&self, root: &str, fields: &[&str]) -> Option<labels::Labels> {
        let (last, parent) = fields.split_last()?;
        let record = field_ref(self.lookup(root)?, parent)?;
        let Value::Record { name, .. } = record.beneath() else {
            return None;
        };
        self.declared_labels(name, last).cloned()
    }

    // --- Expressions ------------------------------------------------------------

    fn eval(&mut self, expr: &'a Expr) -> Flowing {
        self.tick(expr.span())?;
        if self.replaying.is_some() {
            if let Some(value) = self.answered(expr)? {
                return Ok(value);
            }
        }
        match expr {
            Expr::Lit { value, span } => ops::literal(value).map_err(|e| fail(e, *span)),
            Expr::Name { ident, span } => self.eval_name(&ident.text, *span),
            Expr::Field { base, field, span } => self.eval_field(base, &field.text, *span),
            Expr::Call { callee, args, span } => self.eval_call(callee, args, *span),
            Expr::Unary { op, expr, span } => {
                let value = self.eval(expr)?;
                if let Value::Labeled { .. } = value {
                    return labeled_unary(*op, value, *span);
                }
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
            // A set of labels, as a value: the list of its names (ADR-0041).
            Expr::Labels { labels, .. } => Ok(Value::list(
                labels
                    .iter()
                    .map(|label| Value::str(&*label.text))
                    .collect(),
            )),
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
            Expr::Hole { span } => Err(fail(EvalError::Hole { function: None }, *span)),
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
        let held = self.eval(base)?;
        // What is taken from a labeled record carries the record's own labels too (M31).
        let (value, labels) = match &held {
            Value::Labeled { labels, value } => (&**value, Some(labels)),
            plain => (plain, None),
        };
        if let Value::Record { name, fields } = value {
            return fields
                .iter()
                .find(|(f, _)| &**f == field)
                .map(|(_, v)| match labels {
                    Some(labels) => v.clone().labeled(labels),
                    None => v.clone(),
                })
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
        if repair::contents(value).is_some() {
            let needs = format!("`.{field}`");
            return Err(Flow::Fail(self.wrapped(value, base, needs, None, span)));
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
            // Short-circuit: the right side runs only when it decides the result. The
            // result carries the labels of each side that was evaluated (M31).
            let (left, mut labels) = self.boolean(lhs, op)?;
            if left == (op == BinOp::Or) {
                return Ok(Value::bool(left).labeled(&labels));
            }
            let (right, more) = self.boolean(rhs, op)?;
            labels.add(&more);
            return Ok(Value::bool(right).labeled(&labels));
        }
        let l = self.eval(lhs)?;
        let r = self.eval(rhs)?;
        if self.labels_on {
            return self.labeled_binary(op, l, r, (lhs, rhs), span);
        }
        ops::binary(op, &l, &r).map_err(|e| self.binary_failed(e, op, [(&l, lhs), (&r, rhs)], span))
    }

    /// A binary operator with labels on (M31): it computes on the values beneath their
    /// labels, and its result carries all of them. Two lists `++` joins keep each item's
    /// own.
    #[inline(never)]
    fn labeled_binary(
        &self,
        op: BinOp,
        l: Value,
        r: Value,
        (lhs, rhs): (&Expr, &Expr),
        span: Span,
    ) -> Flowing {
        let (l, r, labels) = labels::operands(op == BinOp::Concat, l, r);
        ops::binary(op, &l, &r)
            .map(|v| v.labeled(&labels))
            .map_err(|e| self.binary_failed(e, op, [(&l, lhs), (&r, rhs)], span))
    }

    /// Why a binary operator failed. `m.get(k) + 1`: one side wraps the value the operator
    /// needed, and the repair takes it out.
    fn binary_failed(
        &self,
        e: EvalError,
        op: BinOp,
        [(l, lhs), (r, rhs)]: [(&Value, &Expr); 2],
        span: Span,
    ) -> Flow {
        if matches!(e, EvalError::BadOperands { .. }) {
            let wrapped = |v: &Value| repair::contents(v).is_some();
            let needs = format!("`{}`", op.symbol());
            if wrapped(l) && !wrapped(r) {
                return Flow::Fail(self.wrapped(l, lhs, needs, repair::kind_of(r), span));
            }
            if wrapped(r) && !wrapped(l) {
                return Flow::Fail(self.wrapped(r, rhs, needs, repair::kind_of(l), span));
            }
        }
        fail(e, span)
    }

    fn boolean(&mut self, expr: &'a Expr, op: BinOp) -> Result<(bool, labels::Labels), Flow> {
        let value = match self.eval(expr)? {
            Value::Bool { value } => return Ok((value, labels::Labels::default())),
            labeled @ Value::Labeled { .. } => labeled,
            value => value,
        };
        let (value, labels) = value.into_peeled();
        match value {
            Value::Bool { value } => Ok((value, labels)),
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
        let value = match self.eval(cond)? {
            Value::Bool { value } => return Ok(value),
            // A branch taken on labeled data carries no label: no implicit flows (§11.3).
            labeled @ Value::Labeled { .. } => labeled.into_peeled().0,
            value => value,
        };
        match value {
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
        let held = self.eval(expr)?;
        // What `?` takes out of a labeled value carries its labels; what it returns is
        // the value as it was (M31).
        let (value, labels) = held.peeled();
        if let Value::Variant {
            owner,
            name,
            payload,
        } = value
        {
            match (&**owner, &**name) {
                (value::RESULT, "Ok") | (value::OPTION, "Some") if payload.len() == 1 => {
                    return Ok(payload[0].clone().labeled(&labels));
                }
                (value::RESULT, "Err") | (value::OPTION, "None") => {
                    return Err(Flow::Return(held.clone()));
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
            // A field declared with labels adds them to what is stored in it (M31).
            let value = match self.declared_labels(name, field) {
                Some(labels) => value.labeled(labels),
                None => value,
            };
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
        let held = self.eval(iter)?;
        // Each item taken from a labeled collection carries its labels too (M31).
        let (collection, labels) = held.peeled();
        let Some(items) = ops::iteration_items(collection) else {
            return Err(other(
                format!("cannot iterate over a {}", collection.type_name()),
                span,
            ));
        };
        for item in items.iter() {
            self.env.push(Scope::from([(
                var.to_string(),
                item.clone().labeled(&labels),
            )]));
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

/// A unary operator on a labeled value (M31): computed on the value beneath, and its
/// result carries the labels.
#[inline(never)]
fn labeled_unary(op: wyrd_syntax::ast::UnOp, value: Value, span: Span) -> Flowing {
    let (value, labels) = value.into_peeled();
    ops::unary(op, value)
        .map(|v| v.labeled(&labels))
        .map_err(|e| fail(e, span))
}

/// What a capability operation is given (M31): the values, as a handler answering in
/// the world's place receives them, and with labels on, the same beneath every label,
/// with the labels they carry out of the run.
struct Sent {
    values: Vec<Value>,
    plain: Option<(Vec<Value>, labels::Labels)>,
}

impl Sent {
    fn new(values: Vec<Value>, labels_on: bool) -> Sent {
        let plain = labels_on.then(|| labels::read(&values));
        Sent { values, plain }
    }

    /// The values as the world is given them.
    fn world(&self) -> &[Value] {
        self.plain.as_ref().map_or(&self.values, |(plain, _)| plain)
    }

    /// The labels they carry.
    fn labels(&self) -> labels::Labels {
        self.plain
            .as_ref()
            .map(|(_, labels)| labels.clone())
            .unwrap_or_default()
    }
}

/// The variable an assignment writes and the field path beneath it: `x.a.b` is
/// `x` with `[a, b]`.
/// What compiled code asks the run (M20.6): the interpreter evaluates an expression of
/// the module where compiled code is — its locals in scope, on its call chain, at its
/// depth — exactly as it would have there, and says what it came to.
impl Back for Interpreter<'_> {
    fn interpret(&mut self, site: Site<'_>) -> Answer {
        self.native_stats.called_back += 1;
        self.steps = self.steps.saturating_add(site.steps);
        for name in site.ran {
            self.ran.insert(Arc::from(name));
        }
        let Some(&expr) = self.sites.get(&(site.at.start, site.at.end)) else {
            self.left = Some(other(
                "compiled code asked for an expression the module does not have",
                site.at,
            ));
            return Answer::Left;
        };
        let depth = usize::try_from(site.depth).unwrap_or(usize::MAX);
        let depth = std::mem::replace(&mut self.depth, depth);
        let calls = self.calls.len();
        self.calls
            .extend(site.calls.iter().map(|name| Arc::<str>::from(*name)));
        let scope: Scope = site.scope.into_iter().collect();
        let env = std::mem::replace(&mut self.env, vec![scope]);
        let resumes = std::mem::take(&mut self.resume_stack);
        let result = self.eval(expr);
        self.resume_stack = resumes;
        self.env = env;
        self.calls.truncate(calls);
        self.depth = depth;
        match result {
            Ok(value) => {
                if let Some(asked) = self.asked.last_mut() {
                    asked.push((site.at, value.clone()));
                }
                Answer::Value(value, self.config.step_limit.saturating_sub(self.steps))
            }
            Err(flow @ (Flow::Fail(_) | Flow::Abort { .. })) => {
                self.left = Some(flow);
                Answer::Left
            }
            Err(_) => {
                self.left = Some(other(
                    "control flow left an expression compiled code asked the run for",
                    site.at,
                ));
                Answer::Left
            }
        }
    }
}

/// Every call and function literal in `expr`, by where it is: the expressions compiled
/// code may ask a run to evaluate (M20.6).
fn index_sites<'a>(expr: &'a Expr, sites: &mut HashMap<(u32, u32), &'a Expr>) {
    if let Expr::Call { span, .. } | Expr::Closure { span, .. } = expr {
        sites.insert((span.start, span.end), expr);
    }
    expr.for_each_child(&mut |child| index_sites(child, sites));
}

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
        let Value::Record { fields, .. } = value.beneath() else {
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
        // A field of a labeled record is written beneath the record's labels, which stay.
        if let Value::Labeled { value, .. } = slot {
            slot = Arc::make_mut(value);
        }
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

/// What a program asked a model: the text, the shape to read the answer as (for
/// `extract`), what the model is told first, and the most its answer may be.
struct Asked {
    text: String,
    shape: Option<extract::Shape>,
    system: Option<String>,
    max_tokens: u64,
}

/// A model call's arguments, read: the text, then for `extract` the shape, then
/// `system: text` (for `complete`) and `max_tokens: n`, by name.
fn asked(
    extracting: bool,
    path: &str,
    args: &[Arg],
    values: &[Value],
    span: Span,
) -> Result<Asked, Flow> {
    let Some(text) = values.first().and_then(Value::as_str).map(str::to_string) else {
        return Err(other(format!("`{path}` takes its text first"), span));
    };
    let shape = if extracting {
        match values.get(1).map(extract::shape_of) {
            Some(Ok(shape)) => Some(shape),
            Some(Err(why)) => return Err(other(format!("`{path}`: {why}"), span)),
            None => {
                return Err(other(
                    format!("`{path}` takes a shape after its text"),
                    span,
                ))
            }
        }
    } else {
        None
    };
    // `extract` writes what the model is told; a program adds nothing to it.
    let mut system = shape.as_ref().map(extract::system);
    let mut max_tokens = DEFAULT_MAX_TOKENS;
    let positional = if extracting { 2 } else { 1 };
    for (arg, value) in args.iter().zip(values).skip(positional) {
        let name = arg.name.as_ref().map(|name| name.text.as_str());
        match (name, value) {
            (Some("system"), Value::Str { value }) if !extracting => {
                system = Some(value.to_string());
            }
            (Some("max_tokens"), Value::Int { value }) if *value > 0 => {
                max_tokens = value.unsigned_abs();
            }
            _ => {
                let takes = if extracting {
                    format!("after its text and its shape, `{path}` takes `max_tokens: n`, by name")
                } else {
                    format!(
                        "after its text, `{path}` takes `system: text` and `max_tokens: n`, by \
                         name"
                    )
                };
                return Err(other(takes, span));
            }
        }
    }
    Ok(Asked {
        text,
        shape,
        system,
        max_tokens,
    })
}

/// The headers a program gave a request, or — as an error the program sees — why one
/// of them cannot be sent.
fn headers_of(
    path: &str,
    value: Option<&Value>,
    span: Span,
) -> Result<Result<Vec<(String, String)>, String>, Flow> {
    let mut headers = Vec::new();
    match value {
        None => {}
        Some(Value::Map { entries }) => {
            for (name, value) in entries.iter() {
                let (name, value) = (name.to_value().to_string(), value.to_string());
                if let Some(problem) = header_problem(&name, &value) {
                    return Ok(Err(problem));
                }
                headers.push((name, value));
            }
        }
        Some(_) => return Err(other(format!("`{path}` takes its headers as a map"), span)),
    }
    Ok(Ok(headers))
}

/// What a request sends, and whether it is JSON. Text is sent as it is. A map, a list,
/// or a record is sent as JSON, and the request says so unless the program names a
/// content type itself.
fn body_of(path: &str, value: Option<&Value>, span: Span) -> Result<(String, bool), Flow> {
    match value {
        Some(Value::Str { value }) => Ok((value.to_string(), false)),
        Some(value @ (Value::Map { .. } | Value::List { .. } | Value::Record { .. })) => {
            let json = stdlib::json_of(value).map_err(|error| fail(error, span))?;
            Ok((json, true))
        }
        _ => Err(other(
            format!("`{path}` sends a body: text, or a map, a list, or a record to send as JSON"),
            span,
        )),
    }
}

/// A refusal by the broker, as the failure that stops the run: the sentence, the flag
/// that would permit it where the operator's grant is what refused, and the limit as
/// data.
fn denied(denial: &broker::Denial, span: Span) -> Flow {
    Flow::Fail(refusal(denial, span))
}

/// A refusal by the broker as a runtime error, with no repair yet.
fn refusal(denial: &broker::Denial, span: Span) -> RuntimeError {
    RuntimeError::new(
        EvalError::Denied {
            message: denial.to_string(),
            grant: denial.grant_flag(),
            limit: Some(Box::new(denial.refused())),
        },
        span,
    )
}

/// Where a program gave one of a capability's budgets: the argument as written, and
/// what it came to, in uses or tokens, or in nanodollars for money.
#[derive(Clone, Copy)]
struct BudgetSite<'a> {
    written: &'a Expr,
    given: i128,
}

impl BudgetSite<'_> {
    /// The argument, rewritten to come to `raised`: the number itself where a number
    /// was written, and otherwise what was written plus the difference, so a budget
    /// the program computes is still computed.
    fn raised_to(&self, raised: u64, text: &dyn Fn(i128) -> String) -> String {
        let number = |expr: &Expr| matches!(expr, Expr::Lit { .. });
        let written = match self.written {
            Expr::Unary {
                op: wyrd_syntax::ast::UnOp::Neg,
                expr,
                ..
            } if number(expr) => return text(raised.into()),
            expr if number(expr) => return text(raised.into()),
            expr => wyrd_syntax::format::format_expression(expr, 0),
        };
        let more = text(i128::from(raised) - self.given);
        if matches!(
            self.written,
            Expr::Name { .. } | Expr::Field { .. } | Expr::Call { .. }
        ) {
            format!("{written} + {more}")
        } else {
            format!("({written}) + {more}")
        }
    }
}

/// The budgets a program set on a capability it metered, by kind.
#[derive(Clone, Copy, Default)]
struct MeterSites<'a> {
    uses: Option<BudgetSite<'a>>,
    tokens: Option<BudgetSite<'a>>,
    money: Option<BudgetSite<'a>>,
}

/// The edit that raises a budget a program set: what it says, where, and to what.
struct RaisedBudget<'a> {
    description: String,
    written: &'a Expr,
    replacement: String,
}

/// An amount of nanodollars as a program writes dollars: `0.00075`, `2`.
fn dollars_written(nanodollars: i128) -> String {
    let whole = nanodollars / 1_000_000_000;
    let fraction = nanodollars % 1_000_000_000;
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:09}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// Dollars as nanodollars, keeping the sign: what a budget was written as, before a
/// budget of less than nothing is taken as nothing.
#[allow(clippy::cast_possible_truncation)]
fn signed_nanodollars(usd: f64) -> i128 {
    let nano = (usd * 1e9).round();
    if nano.is_finite() {
        // Past what an `i128` holds, the cast saturates.
        nano as i128
    } else {
        0
    }
}

/// A declared capability's operations: each one's parameters after `self`, in order,
/// with the type each declares.
type Declared = BTreeMap<String, Vec<(String, Option<String>)>>;

/// A value as one an argument can be narrowed to, or what kind of value it is instead.
fn given(value: &Value) -> Given {
    match value {
        Value::Str { value } => Given::Value(Exact::Str(value.to_string())),
        Value::Int { value } => Given::Value(Exact::Int(*value)),
        Value::Bool { value } => Given::Value(Exact::Bool(*value)),
        other => Given::Other(format!("a {}", other.type_name())),
    }
}

/// The most output tokens a model call's answer may take, unless the call says.
const DEFAULT_MAX_TOKENS: u64 = 4096;

/// Tokens allowed for what frames a prompt on the wire — roles, separators — on top of
/// a token for each byte of the prompt itself, when reckoning the most a call could
/// take in.
const MODEL_FRAMING_TOKENS: u64 = 64;

/// Dollars as nanodollars: a budget written `usd: 0.40`. Nothing, for a number that is
/// not a positive amount.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn nanodollars(usd: f64) -> u64 {
    let nano = (usd * 1e9).round();
    if nano.is_finite() && nano > 0.0 {
        // Past what a `u64` holds, the cast saturates: more money than there is.
        nano as u64
    } else {
        0
    }
}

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

//! Native code for Wyrd (Phase 2, §16.2, §17): a module's pure functions, compiled with
//! Cranelift and run in-process.
//!
//! The interpreter is the language's reference semantics, and this crate compiles the
//! part of a module that performs no effects, in two modes. The **integer core** (M19)
//! holds machine words: functions whose parameters and result are `Int` or `Bool`, whose
//! bodies are `let` and `var`, assignment, arithmetic, comparisons, `&&`, `||`, `!`, `if`
//! and `else`, `while`, `break`, `continue`, `return`, and calls to other such functions.
//! The **general mode** (M20.5, `general.rs`) holds handles to the interpreter's own
//! values, and does each operation with the interpreter's own code: text, floats, lists,
//! maps, records, enums, `Option` and `Result`, `match`, `for`, `?`, and the prelude's
//! pure methods and functions. Neither performs an effect itself. What compiled code
//! does not do — an effect, an operation on a capability or a principal, a call of a
//! function that did not compile, a function literal — it asks the run for (M20.6), and
//! the interpreter evaluates that expression where compiled code is, exactly as it would
//! have: so every effect is the interpreter's, through its broker, and compiled code
//! reaches nothing outside itself — no host, no broker, no capability — and the
//! authority story is unchanged: there is nothing to authorize. Everything else stays
//! with the interpreter, and [`Native::report`] says which functions compiled, how many
//! expressions each asks the run for, and, for each that did not compile, why.
//!
//! What the interpreter guarantees, compiled code keeps, and the differential tests hold
//! the two to the same answers: integer arithmetic is checked, so overflow and division
//! by zero stop the run with the interpreter's diagnostic (`W3006`) at the same place;
//! recursion deeper than the interpreter's limit stops the run (`W3009`), not the
//! process; and a run has a budget of steps (`W3009`), so a loop that never ends stops
//! instead of hanging. A compiled step is coarser than the interpreter's — one for each
//! call and each turn of a loop — so the same budget allows more work natively. In the
//! general mode a failure is handed back: the interpreter runs the call again and
//! reports what it meets in full, with its repair.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cranelift_codegen::ir::{
    condcodes::IntCC, types, AbiParam, BlockArg, FuncRef, InstBuilder, MemFlagsData, Signature,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, FuncId, Linkage, Module as _};
use wyrd_eval::{
    Alone, Back, Compiled, EvalError, NativeCall, NativeLimits, NativeOutcome, RuntimeError, Value,
};
use wyrd_syntax::ast::{
    AssignOp, BinOp, Block, Expr, FnBody, FnSig, Item, Lit, Module, Stmt, Type, UnOp,
};
use wyrd_syntax::Span;

mod general;

/// What a value of the integer core is. `Unit` is what a statement gives; `Never` is
/// what `return`, `break`, and `continue` give, since control does not come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Int,
    Bool,
    Unit,
    Never,
}

impl Ty {
    fn named(self) -> &'static str {
        match self {
            Ty::Int => "`Int`",
            Ty::Bool => "`Bool`",
            Ty::Unit => "nothing",
            Ty::Never => "no value",
        }
    }
}

/// Whether one function of the module was compiled, and if not, why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FunctionReport {
    /// The function's name.
    pub name: String,
    /// Whether it was compiled.
    pub native: bool,
    /// How many expressions in it compiled code asks the run to evaluate (M20.6).
    #[serde(skip_serializing_if = "is_zero")]
    pub asks: usize,
    /// Why it was left to the interpreter, when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// How far a compiled run may go: the interpreter's depth limit and a budget of steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Calls deep, counting the entry point as one, as the interpreter counts them.
    pub depth: u64,
    /// Calls and turns of a loop.
    pub steps: u64,
}

impl Default for Limits {
    fn default() -> Self {
        let interpreter = wyrd_eval::RunConfig::default();
        Self {
            depth: interpreter.depth_limit as u64,
            steps: interpreter.step_limit,
        }
    }
}

/// What a compiled run gave back: its entry point's value, and the steps it took.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeRun {
    /// What the entry point returned.
    pub value: Value,
    /// The steps it took: calls and turns of a loop.
    pub steps: u64,
}

/// The state a compiled run shares with the code it runs: why it stopped, where, how
/// deep it is, the steps left, the depth allowed, and where to mark the functions that
/// ran. Every compiled function is handed a pointer to it.
#[repr(C)]
#[derive(Debug, Default)]
struct Frame {
    failure: i64,
    at: i64,
    depth: i64,
    steps: i64,
    depth_limit: i64,
    /// The address of the words in which each compiled function sets its own bit when
    /// it runs: one bit for each, in the order they were declared.
    ran: usize,
    /// The address of the heap of values the call holds (M20.5), or 0 for a call of
    /// the integer core, which holds none.
    heap: usize,
}

const FAILURE: i32 = 0;
const AT: i32 = 8;
const DEPTH: i32 = 16;
const STEPS: i32 = 24;
const DEPTH_LIMIT: i32 = 32;
const RAN: i32 = 40;

/// Why compiled code stopped, as it writes it into the frame.
const ADD: i64 = 1;
const SUB: i64 = 2;
const MUL: i64 = 3;
const DIV: i64 = 4;
const REM: i64 = 5;
const NEG: i64 = 6;
const DIVISION_BY_ZERO: i64 = 7;
const TOO_DEEP: i64 = 8;
const OUT_OF_STEPS: i64 = 9;
/// Compiled code met what only the interpreter reports in full: run the call there.
const INTERPRET: i64 = 10;
/// Evaluation left the call through an expression compiled code asked the run for: the
/// run goes on with where it went (M20.6).
const LEFT: i64 = 11;

/// A module's integer core, compiled: the code, and which functions it holds.
pub struct Native {
    jit: JITModule,
    /// Each compiled function: its trampoline, which every caller outside compiled code
    /// calls it through, and the kinds of its parameters and result.
    compiled: HashMap<String, Entry>,
    /// The compiled functions' names, in the order of their bits.
    names: Vec<String>,
    spans: Vec<Span>,
    report: Vec<FunctionReport>,
    /// What compiled code in the general mode refers to by number.
    tables: Arc<general::Tables>,
    /// The expressions compiled code asks the run for, by where they are (M20.6).
    asked: HashSet<(u32, u32)>,
    /// The functions a call of which may ask the run for something: compiled code alone
    /// has no run to ask, so `Native::run` does not run them.
    asking: HashSet<String>,
}

/// One compiled function, as a caller outside compiled code sees it.
struct Entry {
    trampoline: FuncId,
    mode: Mode,
    arity: usize,
}

/// How a compiled function holds its values: as numbers, in the integer core, or as
/// handles to the call's heap, in the general mode.
#[derive(Clone, Debug)]
enum Mode {
    Core { params: Vec<Ty>, ret: Ty },
    General,
}

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Native")
            .field("report", &self.report)
            .finish_non_exhaustive()
    }
}

/// A function's shape, as the integer core has it.
struct Shape<'a> {
    sig: &'a FnSig,
    body: &'a Block,
    params: Vec<Ty>,
    ret: Ty,
}

/// Compile the integer core of `module`. Never fails on a program: what is outside the
/// core is reported, not refused.
///
/// # Errors
///
/// When Cranelift cannot target this machine, or rejects code this crate made — the
/// second is a bug here, and the message says what Cranelift said.
pub fn compile(module: &Module) -> Result<Native, String> {
    let (shapes, order, mut report) = core(module);
    let program = general::Program::of(module);
    let general = general_core(module, &program, &shapes, &mut report);
    let modes = modes_of(&shapes, &general);
    let mut native = Native::empty()?;
    let rt_ids = runtime(&mut native.jit)?;
    let mut ids = HashMap::new();
    let mut names: Vec<&str> = modes.keys().copied().collect();
    names.sort_unstable();
    let arity = |name: &str| {
        shapes
            .get(name)
            .map_or_else(|| general[name].0.params.len(), |s| s.params.len())
    };
    for name in &names {
        let sig = signature(&native.jit, arity(name));
        let id = native
            .jit
            .declare_function(&format!("wyrd_{name}"), Linkage::Local, &sig)
            .map_err(|why| format!("declaring `{name}`: {why}"))?;
        ids.insert(*name, id);
    }
    let mut tables = general::Tables::default();
    let mut builder_context = FunctionBuilderContext::new();
    let frontend = native.jit.target_config();
    // A function's bit in the frame's record of what ran is its place among the names.
    for (bit, name) in names.iter().enumerate() {
        let mut context = native.jit.make_context();
        context.func.signature = native
            .jit
            .declarations()
            .get_function_decl(ids[name])
            .signature
            .clone();
        {
            let builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
            let mut lower = Lower {
                b: builder,
                frame: None,
                scopes: Vec::new(),
                loops: Vec::new(),
                refs: HashMap::new(),
                ids: &ids,
                modes: &modes,
                jit: &mut native.jit,
                spans: &mut native.spans,
                rt_ids: &rt_ids,
                rt_refs: HashMap::new(),
                tables: &mut tables,
                program: &program,
                mark: None,
            };
            match (shapes.get(name), general.get(name)) {
                (Some(s), _) => lower.function(s, bit),
                (None, Some((sig, body, _))) => lower.general_function(sig, body, bit),
                (None, None) => unreachable!("every name here compiles one way"),
            }
            let Lower { b, .. } = lower;
            b.finalize(frontend);
        }
        native
            .jit
            .define_function(ids[name], &mut context)
            .map_err(|why| format!("compiling `{name}`: {why:?}"))?;
        native.jit.clear_context(&mut context);
    }
    for name in &names {
        let id = trampoline(
            &mut native.jit,
            &mut builder_context,
            name,
            ids[name],
            arity(name),
        )?;
        let entry = Entry {
            trampoline: id,
            mode: modes[name].clone(),
            arity: arity(name),
        };
        native.compiled.insert((*name).to_string(), entry);
    }
    native
        .jit
        .finalize_definitions()
        .map_err(|why| format!("finishing the code: {why}"))?;
    native.names = names.iter().map(|name| (*name).to_string()).collect();
    tables.functions.clone_from(&native.names);
    tables.words = native.words();
    native.asked = tables
        .sites
        .iter()
        .map(|site| (site.at.start, site.at.end))
        .collect();
    native.asking = asking(&general);
    native.tables = Arc::new(tables);
    let asks = general
        .iter()
        .map(|(name, (_, _, checked))| (*name, checked.asks))
        .collect();
    native.report = reported(order, &modes, report, &asks);
    Ok(native)
}

/// The runtime's functions, declared to the JIT as compiled code imports them.
fn runtime(jit: &mut JITModule) -> Result<HashMap<&'static str, FuncId>, String> {
    let mut ids = HashMap::new();
    for (name, _, count) in general::runtime() {
        let sig = signature(jit, count);
        let id = jit
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|why| format!("declaring the runtime's `{name}`: {why}"))?;
        ids.insert(name, id);
    }
    Ok(ids)
}

/// The functions in the general mode, with what checking each found.
type General<'a> = HashMap<&'a str, (&'a FnSig, &'a Block, general::Checked)>;

/// The functions a call of which may ask the run for something: those that ask, and those
/// that call one that does (M20.6).
fn asking(general: &General) -> HashSet<String> {
    let mut asking: HashSet<String> = general
        .iter()
        .filter(|(_, (_, _, checked))| checked.asks > 0)
        .map(|(name, _)| (*name).to_string())
        .collect();
    loop {
        let more: Vec<String> = general
            .iter()
            .filter(|(name, (_, _, checked))| {
                !asking.contains(**name)
                    && checked.calls.iter().any(|callee| asking.contains(callee))
            })
            .map(|(name, _)| (*name).to_string())
            .collect();
        if more.is_empty() {
            return asking;
        }
        asking.extend(more);
    }
}

/// How each function that compiles holds its values: the integer core's as numbers of
/// their kinds, the general mode's as handles.
fn modes_of<'a>(
    shapes: &HashMap<&'a str, Shape<'a>>,
    general: &General<'a>,
) -> HashMap<&'a str, Mode> {
    let core = shapes.iter().map(|(name, s)| {
        let mode = Mode::Core {
            params: s.params.clone(),
            ret: s.ret,
        };
        (*name, mode)
    });
    core.chain(general.keys().map(|name| (*name, Mode::General)))
        .collect()
}

/// The signature every piece of compiled code has, the runtime's included: the frame's
/// address, then `words` words, giving one word back.
fn signature(jit: &JITModule, words: usize) -> Signature {
    let mut sig = jit.make_signature();
    sig.call_conv = jit.isa().default_call_conv();
    sig.params
        .push(AbiParam::new(jit.target_config().pointer_type()));
    for _ in 0..words {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig.returns.push(AbiParam::new(types::I64));
    sig
}

/// The report of a compile, in the module's order: each function, whether it compiled,
/// how many expressions in it compiled code asks the run for, and why not when it did not.
fn reported(
    order: Vec<&str>,
    modes: &HashMap<&str, Mode>,
    report: Vec<(&str, Option<String>)>,
    asks: &HashMap<&str, usize>,
) -> Vec<FunctionReport> {
    let why: HashMap<&str, Option<String>> = report.into_iter().collect();
    order
        .into_iter()
        .map(|name| {
            let native = modes.contains_key(name);
            FunctionReport {
                name: name.to_string(),
                native,
                asks: asks.get(name).copied().unwrap_or(0),
                why_not: if native {
                    None
                } else {
                    why.get(name).cloned().flatten()
                },
            }
        })
        .collect()
}

/// The functions outside the integer core that compile in the general mode: those that
/// use only what the general mode lowers or asks the run for — to a fixpoint, since a call
/// of a function that does not compile is asked for, and its arguments must then be ones
/// the run can evaluate. The reason each other one does not is put in `report`, in place
/// of the integer core's.
fn general_core<'a>(
    module: &'a Module,
    program: &general::Program<'a>,
    shapes: &HashMap<&'a str, Shape<'a>>,
    report: &mut [(&'a str, Option<String>)],
) -> General<'a> {
    let mut candidates: HashMap<&str, (&FnSig, &Block)> = HashMap::new();
    for item in &module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        let name = sig.name.text.as_str();
        if shapes.contains_key(name) {
            continue;
        }
        let FnBody::Block { block } = body else {
            continue;
        };
        candidates.insert(name, (sig, block));
    }
    let mut why: HashMap<&str, String> = HashMap::new();
    loop {
        let compiled: HashSet<&str> = shapes.keys().chain(candidates.keys()).copied().collect();
        let mut checked = HashMap::new();
        let mut dropped = Vec::new();
        for (name, (sig, body)) in &candidates {
            match general::check(sig, body, program, &compiled) {
                Ok(found) => {
                    checked.insert(*name, found);
                }
                Err(reason) => dropped.push((*name, reason)),
            }
        }
        if dropped.is_empty() {
            for entry in report.iter_mut() {
                if let Some(reason) = why.remove(entry.0) {
                    entry.1 = Some(reason);
                }
            }
            return candidates
                .into_iter()
                .filter_map(|(name, (sig, body))| {
                    checked.remove(name).map(|found| (name, (sig, body, found)))
                })
                .collect();
        }
        for (name, reason) in dropped {
            candidates.remove(name);
            why.insert(name, reason);
        }
    }
}

impl Native {
    fn empty() -> Result<Self, String> {
        let mut flags = settings::builder();
        for (setting, value) in [
            ("opt_level", "speed"),
            ("use_colocated_libcalls", "false"),
            ("is_pic", "false"),
        ] {
            flags
                .set(setting, value)
                .map_err(|why| format!("setting `{setting}`: {why}"))?;
        }
        let isa = cranelift_native::builder()
            .map_err(|why| format!("this machine cannot be targeted: {why}"))?
            .finish(settings::Flags::new(flags))
            .map_err(|why| format!("this machine cannot be targeted: {why}"))?;
        let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
        for (name, address, _) in general::runtime() {
            builder.symbol(name, address);
        }
        Ok(Self {
            jit: JITModule::new(builder),
            compiled: HashMap::new(),
            names: Vec::new(),
            spans: Vec::new(),
            report: Vec::new(),
            tables: Arc::new(general::Tables::default()),
            asked: HashSet::new(),
            asking: HashSet::new(),
        })
    }

    /// Each function of the module, in source order: whether it was compiled, and if
    /// not, why.
    #[must_use]
    pub fn report(&self) -> &[FunctionReport] {
        &self.report
    }

    /// Why `entry` cannot be run as compiled code, if it cannot.
    #[must_use]
    pub fn why_not(&self, entry: &str) -> Option<String> {
        match self.compiled.get(entry) {
            Some(_) if self.asking.contains(entry) => Some(format!(
                "`{entry}` asks the run for what compiled code does not do itself — an \
                 effect, an operation on authority, a call it does not make — so it runs as \
                 compiled code only inside a run, which `--compiled` gives it"
            )),
            Some(found) if found.arity == 0 => None,
            Some(_) => Some(format!(
                "`{entry}` takes arguments, and a compiled entry point takes none yet"
            )),
            None => Some(
                self.report
                    .iter()
                    .find(|f| f.name == entry)
                    .and_then(|f| f.why_not.clone())
                    .map_or_else(
                        || format!("there is no function `{entry}`"),
                        |why| format!("`{entry}` is not in the integer core: {why}"),
                    ),
            ),
        }
    }

    /// Run `entry` as compiled code, on a thread of its own with a stack sized for the
    /// depth allowed, as an interpreted run has.
    ///
    /// # Errors
    ///
    /// The failure that stopped it — an overflow, a division by zero, recursion past the
    /// depth limit, the budget of steps spent — as the interpreter would report it; or,
    /// when `entry` was not compiled, why not. A failure compiled code in the general
    /// mode leaves to the interpreter is not reported here: run the entry point on the
    /// interpreter to have it in full (`wyrd run --native` does).
    pub fn run(&self, entry: &str, limits: Limits) -> Result<NativeRun, RuntimeError> {
        if let Some(why) = self.why_not(entry) {
            return Err(RuntimeError::new(EvalError::Other(why), Span::new(0, 0)));
        }
        let limits = NativeLimits {
            depth: 1,
            depth_limit: limits.depth,
            steps: limits.steps,
        };
        let stack = usize::try_from(limits.depth_limit)
            .unwrap_or(usize::MAX)
            .saturating_mul(1024)
            .clamp(64 << 20, 1 << 30);
        // The code and a heap go to the thread; the module that holds the code stays.
        let mode = self.compiled[entry].mode.clone();
        let code = self.trampoline(entry);
        let words = self.words();
        let tables = Arc::clone(&self.tables);
        let holds = matches!(mode, Mode::General);
        let ran = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(stack)
                .spawn_scoped(scope, move || {
                    let mut alone = Alone;
                    let mut heap =
                        holds.then(|| general::Heap::new(tables, &mut alone, held(limits.steps)));
                    let (value, frame, ran) = invoke(code, &[], limits, words, heap.as_mut());
                    let budget = heap.as_ref().map_or(held(limits.steps), |heap| heap.budget);
                    let held = heap.and_then(|heap| heap.value(value).cloned());
                    (value, frame, ran, held, budget)
                })
                .map(std::thread::ScopedJoinHandle::join)
        });
        let Ok(Ok((value, frame, ran, held, budget))) = ran else {
            return Err(RuntimeError::new(
                EvalError::Other("the compiled run could not be started".to_string()),
                Span::new(0, 0),
            ));
        };
        let (outcome, steps, _) = self.outcome(value, &frame, &ran, limits, budget);
        match (outcome, &mode) {
            (Ok(_), Mode::General) => held.map_or_else(
                || {
                    Err(RuntimeError::new(
                        EvalError::Other(INTERPRETED.to_string()),
                        Span::new(0, 0),
                    ))
                },
                |value| Ok(NativeRun { value, steps }),
            ),
            (Ok(value), Mode::Core { ret, .. }) => Ok(NativeRun {
                value: if *ret == Ty::Bool {
                    Value::bool(value != 0)
                } else {
                    Value::int(value)
                },
                steps,
            }),
            (Err((error, at)), _) => Err(RuntimeError::new(error, at)),
        }
    }

    /// Whether `name` compiled in the general mode, holding values beyond numbers.
    #[must_use]
    pub fn holds_values(&self, name: &str) -> bool {
        self.compiled
            .get(name)
            .is_some_and(|entry| matches!(entry.mode, Mode::General))
    }

    /// The address of `name`'s trampoline.
    fn trampoline(&self, name: &str) -> usize {
        self.jit
            .get_finalized_function(self.compiled[name].trampoline) as usize
    }

    /// How many words the bits of the functions that ran take.
    fn words(&self) -> usize {
        self.names.len().div_ceil(64).max(1)
    }

    /// What a call came to, read off the frame it ran with and the bits it set: the steps
    /// are those spent from `budget`, what it had when it was called or last asked the run.
    #[allow(clippy::type_complexity)]
    fn outcome(
        &self,
        value: i64,
        frame: &Frame,
        ran: &[u64],
        limits: NativeLimits,
        budget: u64,
    ) -> (Result<i64, (EvalError, Span)>, u64, Vec<String>) {
        let left = u64::try_from(frame.steps.max(0)).unwrap_or(0);
        let used = budget.saturating_sub(left);
        let names = self
            .names
            .iter()
            .enumerate()
            .filter(|(bit, _)| {
                ran.get(bit / 64)
                    .is_some_and(|word| word & (1 << (bit % 64)) != 0)
            })
            .map(|(_, name)| name.clone())
            .collect();
        let outcome = if frame.failure == 0 {
            Ok(value)
        } else {
            let at = usize::try_from(frame.at)
                .ok()
                .and_then(|at| self.spans.get(at).copied())
                .unwrap_or(Span::new(0, 0));
            let error = match frame.failure {
                ADD => EvalError::Overflow("+"),
                SUB | NEG => EvalError::Overflow("-"),
                MUL => EvalError::Overflow("*"),
                DIV => EvalError::Overflow("/"),
                REM => EvalError::Overflow("%"),
                DIVISION_BY_ZERO => EvalError::DivisionByZero,
                TOO_DEEP => EvalError::StackOverflow(
                    usize::try_from(limits.depth_limit).unwrap_or(usize::MAX),
                ),
                OUT_OF_STEPS => EvalError::NativeStepLimit(limits.steps),
                INTERPRET => EvalError::Other(INTERPRETED.to_string()),
                LEFT => EvalError::Other("compiled code left the call through the run".to_string()),
                other => EvalError::Other(format!("compiled code stopped for reason {other}")),
            };
            Err((error, at))
        };
        (outcome, used, names)
    }
}

/// A run calls compiled code through this (M20): on the run's own thread, at the run's
/// depth, from the run's budget of steps.
impl Compiled for Native {
    fn has(&self, name: &str) -> bool {
        self.compiled.contains_key(name)
    }

    fn asks(&self, at: Span) -> bool {
        self.asked.contains(&(at.start, at.end))
    }

    fn call(
        &self,
        name: &str,
        args: &[Value],
        limits: NativeLimits,
        back: &mut dyn Back,
    ) -> NativeCall {
        let interpret = || NativeCall {
            outcome: NativeOutcome::Interpret,
            steps: 0,
            ran: Vec::new(),
        };
        let Some(entry) = self.compiled.get(name) else {
            return interpret();
        };
        if args.len() != entry.arity {
            return interpret();
        }
        let code = self.trampoline(name);
        match &entry.mode {
            Mode::Core { params, ret } => {
                let mut given = Vec::with_capacity(args.len());
                for (arg, kind) in args.iter().zip(params) {
                    given.push(match (arg, kind) {
                        (Value::Int { value }, Ty::Int) => *value,
                        (Value::Bool { value }, Ty::Bool) => i64::from(*value),
                        _ => return interpret(),
                    });
                }
                let (value, frame, ran) = invoke(code, &given, limits, self.words(), None);
                let call = self.outcome(value, &frame, &ran, limits, held(limits.steps));
                let outcome = match call.0 {
                    Ok(value) if *ret == Ty::Bool => NativeOutcome::Value(Value::bool(value != 0)),
                    Ok(value) => NativeOutcome::Value(Value::int(value)),
                    Err((error, at)) => NativeOutcome::Failed(error, at),
                };
                NativeCall {
                    outcome,
                    steps: call.1,
                    ran: call.2,
                }
            }
            Mode::General => {
                let mut heap =
                    general::Heap::new(Arc::clone(&self.tables), back, held(limits.steps));
                let given: Vec<i64> = args.iter().map(|arg| heap.push(arg.clone())).collect();
                let (handle, frame, ran) =
                    invoke(code, &given, limits, self.words(), Some(&mut heap));
                let (outcome, steps, ran) = self.outcome(handle, &frame, &ran, limits, heap.budget);
                let outcome = match outcome {
                    // Evaluation left through the run: the run goes on with where it went.
                    Err(_) if frame.failure == LEFT => NativeOutcome::Left,
                    Ok(handle) => heap
                        .value(handle)
                        .cloned()
                        .map_or(NativeOutcome::Interpret, NativeOutcome::Value),
                    // The budget is spent: running it again could not finish either.
                    Err((error @ EvalError::NativeStepLimit(_), at)) => {
                        NativeOutcome::Failed(error, at)
                    }
                    // Anything else the interpreter reports in full, by running it.
                    Err(_) => NativeOutcome::Interpret,
                };
                NativeCall {
                    outcome,
                    steps,
                    ran,
                }
            }
        }
    }
}

/// What `Native::run` says of a failure it leaves to the interpreter.
pub const INTERPRETED: &str =
    "compiled code met a failure the interpreter reports: run the entry point on it";

/// Compile a module for a run: what a run's configuration names to have its core run
/// as native code (`wyrd_eval::RunConfig::compile`).
///
/// # Errors
///
/// As [`compile`].
pub fn tiered(module: &Module) -> Result<Box<dyn Compiled>, String> {
    Ok(Box::new(compile(module)?))
}

/// The steps a frame can hold of `steps`: all of them, up to the most an `i64` holds. A
/// budget is counted from what the frame holds, so the steps a call spent are never more
/// than it was given.
pub(crate) fn held(steps: u64) -> u64 {
    steps.min(i64::MAX.unsigned_abs())
}

/// Call compiled code through a trampoline, with a frame set for `limits`, a clear word
/// for every 64 functions, and the heap of values, if the call holds any: what it gave
/// back, the frame as it left it, and the bits of the functions that ran.
fn invoke(
    code: usize,
    args: &[i64],
    limits: NativeLimits,
    words: usize,
    heap: Option<&mut general::Heap<'_>>,
) -> (i64, Frame, Vec<u64>) {
    let mut ran = vec![0u64; words];
    let mut frame = Frame {
        depth: i64::try_from(limits.depth).unwrap_or(i64::MAX),
        steps: i64::try_from(limits.steps).unwrap_or(i64::MAX),
        depth_limit: i64::try_from(limits.depth_limit).unwrap_or(i64::MAX),
        ran: ran.as_mut_ptr() as usize,
        heap: heap.map_or(0, |heap| std::ptr::from_mut(heap) as usize),
        ..Frame::default()
    };
    let value = call(code, &mut frame, args);
    (value, frame, ran)
}

/// Call compiled code: a trampoline, through the frame, with its arguments.
#[allow(unsafe_code)]
fn call(code: usize, frame: &mut Frame, args: &[i64]) -> i64 {
    // SAFETY: `code` is the address Cranelift's JIT gave for a trampoline this crate
    // defined, finalized, and still holds: the `Native` that owns the code outlives the
    // call, which borrows it. Every trampoline was declared with the ISA's default
    // calling convention — which `extern "C"` is on this target — taking two pointers and
    // returning one 64-bit integer, which is this type. It reads as many `i64`s from
    // `args` as its function takes, and the caller passes exactly that many (a call from
    // a run is checked against the arity its entry records; `run` calls only entry
    // points that take none).
    // The code reads and writes only the seven fields of the `#[repr(C)]` `Frame` it is
    // handed, at the offsets declared above, and the words `ran` points at, which the
    // caller allocated with a bit for every compiled function and keeps until this
    // returns; it calls only other functions compiled with it, and the runtime in
    // `general`, which reaches the heap `heap` points at — kept by the caller as long.
    let entry: extern "C" fn(*mut Frame, *const i64) -> i64 = unsafe { std::mem::transmute(code) };
    entry(frame, args.as_ptr())
}

/// A trampoline for `function`: one signature for every caller outside compiled code —
/// the frame and a pointer to the arguments — whatever the function takes.
fn trampoline(
    jit: &mut JITModule,
    builder_context: &mut FunctionBuilderContext,
    name: &str,
    function: FuncId,
    arity: usize,
) -> Result<FuncId, String> {
    let pointer = jit.target_config().pointer_type();
    let mut sig = jit.make_signature();
    sig.call_conv = jit.isa().default_call_conv();
    sig.params.push(AbiParam::new(pointer));
    sig.params.push(AbiParam::new(pointer));
    sig.returns.push(AbiParam::new(types::I64));
    let id = jit
        .declare_function(&format!("wyrd_enter_{name}"), Linkage::Local, &sig)
        .map_err(|why| format!("declaring the way into `{name}`: {why}"))?;
    let mut context = jit.make_context();
    context.func.signature = sig;
    {
        let mut b = FunctionBuilder::new(&mut context.func, builder_context);
        let block = b.create_block();
        b.append_block_params_for_function_params(block);
        b.switch_to_block(block);
        b.seal_block(block);
        let frame = b.block_params(block)[0];
        let given = b.block_params(block)[1];
        let mut args = vec![frame];
        for k in 0..arity {
            let offset =
                i32::try_from(k * 8).map_err(|_| format!("`{name}` takes too many arguments"))?;
            args.push(
                b.ins()
                    .load(types::I64, MemFlagsData::trusted(), given, offset),
            );
        }
        let callee = jit.declare_func_in_func(function, b.func);
        let call = b.ins().call(callee, &args);
        let value = b.inst_results(call)[0];
        b.ins().return_(&[value]);
        b.finalize(jit.target_config());
    }
    jit.define_function(id, &mut context)
        .map_err(|why| format!("compiling the way into `{name}`: {why:?}"))?;
    jit.clear_context(&mut context);
    Ok(id)
}

/// The functions of `module` in the integer core, by name; every function's name, in
/// source order; and why each one left out was left out.
#[allow(clippy::type_complexity)]
fn core(
    module: &Module,
) -> (
    HashMap<&str, Shape<'_>>,
    Vec<&str>,
    Vec<(&str, Option<String>)>,
) {
    let mut report = Vec::new();
    let mut shapes: HashMap<&str, Shape> = HashMap::new();
    let mut order = Vec::new();
    for item in &module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        let name = sig.name.text.as_str();
        order.push(name);
        match shape(sig, body) {
            Ok(found) => {
                shapes.insert(name, found);
            }
            Err(why) => report.push((name, Some(why))),
        }
    }
    // A body is in the core only if everything it calls is: drop what is not until
    // nothing more drops.
    loop {
        let signatures: HashMap<&str, (Vec<Ty>, Ty)> = shapes
            .iter()
            .map(|(name, s)| (*name, (s.params.clone(), s.ret)))
            .collect();
        let dropped: Vec<(&str, String)> = shapes
            .iter()
            .filter_map(|(name, s)| check_body(s, &signatures).err().map(|why| (*name, why)))
            .collect();
        if dropped.is_empty() {
            break;
        }
        for (name, why) in dropped {
            shapes.remove(name);
            report.push((name, Some(why)));
        }
    }
    (shapes, order, report)
}

/// A type the integer core has, as a signature writes it.
fn core_type(ty: Option<&Type>) -> Option<Ty> {
    match ty? {
        Type::Named { path, args, .. } if args.is_empty() && path.segments.len() == 1 => {
            match path.segments[0].text.as_str() {
                "Int" => Some(Ty::Int),
                "Bool" => Some(Ty::Bool),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A function's signature, as the integer core takes it, or why it is outside.
fn shape<'a>(sig: &'a FnSig, body: &'a FnBody) -> Result<Shape<'a>, String> {
    let FnBody::Block { block } = body else {
        return Err("it has no body yet".to_string());
    };
    if !sig.requires.is_empty() || !sig.ensures.is_empty() {
        return Err("its contracts are not compiled yet".to_string());
    }
    if !sig.uses.is_empty() {
        return Err("it performs effects, and compiled code performs none yet".to_string());
    }
    let params = sig
        .params
        .iter()
        .map(|p| {
            core_type(p.ty.as_ref()).ok_or_else(|| {
                format!(
                    "its parameter `{}` is not declared `Int` or `Bool`",
                    p.name.text
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ret = core_type(sig.ret.as_ref())
        .ok_or_else(|| "its result is not declared `Int` or `Bool`".to_string())?;
    Ok(Shape {
        sig,
        body: block,
        params,
        ret,
    })
}

/// Whether a body stays in the integer core, given the functions that do.
fn check_body(s: &Shape, signatures: &HashMap<&str, (Vec<Ty>, Ty)>) -> Result<(), String> {
    let mut check = Check {
        signatures,
        scopes: vec![s
            .sig
            .params
            .iter()
            .zip(&s.params)
            .map(|(p, ty)| (p.name.text.clone(), (*ty, p.mutable)))
            .collect()],
        loops: 0,
        ret: s.ret,
    };
    let got = check.block(s.body)?;
    if got == s.ret || got == Ty::Never {
        Ok(())
    } else {
        Err(format!(
            "its body gives {} where it declares {}",
            got.named(),
            s.ret.named()
        ))
    }
}

/// The type walk that decides what is in the core: every value an `Int` or a `Bool`.
struct Check<'s> {
    signatures: &'s HashMap<&'s str, (Vec<Ty>, Ty)>,
    scopes: Vec<HashMap<String, (Ty, bool)>>,
    loops: usize,
    ret: Ty,
}

impl Check<'_> {
    fn local(&self, name: &str) -> Option<(Ty, bool)> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn block(&mut self, block: &Block) -> Result<Ty, String> {
        self.scopes.push(HashMap::new());
        let mut diverges = false;
        for stmt in &block.stmts {
            diverges |= self.stmt(stmt)? == Ty::Never;
        }
        let tail = match &block.tail {
            Some(tail) => self.expr(tail)?,
            None => Ty::Unit,
        };
        self.scopes.pop();
        Ok(if diverges { Ty::Never } else { tail })
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<Ty, String> {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                value,
                ..
            } => {
                let ty = self.expr(value)?;
                if !matches!(ty, Ty::Int | Ty::Bool) {
                    return Err(format!("`{}` is bound to {}", name.text, ty.named()));
                }
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name.text.clone(), (ty, *mutable));
                }
                Ok(Ty::Unit)
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                let Expr::Name { ident, .. } = target else {
                    return Err("it assigns to a field".to_string());
                };
                let (ty, mutable) = self
                    .local(&ident.text)
                    .ok_or_else(|| format!("`{}` is not a local", ident.text))?;
                if !mutable {
                    return Err(format!("`{}` is not a `var`", ident.text));
                }
                let given = self.expr(value)?;
                let fits = match op {
                    AssignOp::Set => given == ty || given == Ty::Never,
                    AssignOp::Add | AssignOp::Sub => ty == Ty::Int && given == Ty::Int,
                };
                if fits {
                    Ok(Ty::Unit)
                } else {
                    Err(format!("`{}` is given {}", ident.text, given.named()))
                }
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
        }
    }

    /// A call: of a function in the core, by name, with its arguments in order.
    fn call(&mut self, callee: &Expr, args: &[wyrd_syntax::ast::Arg]) -> Result<Ty, String> {
        let Expr::Name { ident, .. } = callee else {
            return Err("it calls a method, which is not compiled yet".to_string());
        };
        let (params, ret) = self
            .signatures
            .get(ident.text.as_str())
            .ok_or_else(|| format!("it calls `{}`, which is not compiled", ident.text))?;
        if args.len() != params.len() || args.iter().any(|a| a.name.is_some()) {
            return Err(format!(
                "its call of `{}` does not give its arguments in order",
                ident.text
            ));
        }
        for (arg, want) in args.iter().zip(params) {
            let got = self.expr(&arg.value)?;
            if got != *want && got != Ty::Never {
                return Err(format!(
                    "its call of `{}` gives {} for {}",
                    ident.text,
                    got.named(),
                    want.named()
                ));
            }
        }
        Ok(*ret)
    }

    fn expr(&mut self, expr: &Expr) -> Result<Ty, String> {
        match expr {
            Expr::Lit { value, .. } => match value {
                Lit::Int { text } => text
                    .parse::<i64>()
                    .map(|_| Ty::Int)
                    .map_err(|_| format!("`{text}` is past what an `Int` holds")),
                Lit::Bool { .. } => Ok(Ty::Bool),
                _ => Err("it uses text or a `Float`, which are not compiled yet".to_string()),
            },
            Expr::Name { ident, .. } => self
                .local(&ident.text)
                .map(|(ty, _)| ty)
                .ok_or_else(|| format!("`{}` is not a local of an `Int` or a `Bool`", ident.text)),
            Expr::Unary { op, expr, .. } => {
                let inner = self.expr(expr)?;
                match (op, inner) {
                    (UnOp::Neg, Ty::Int) => Ok(Ty::Int),
                    (UnOp::Not, Ty::Bool) => Ok(Ty::Bool),
                    _ => Err("it applies `-` or `!` to what it does not take".to_string()),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (l, r) = (self.expr(lhs)?, self.expr(rhs)?);
                match (op, l, r) {
                    (
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem,
                        Ty::Int,
                        Ty::Int,
                    ) => Ok(Ty::Int),
                    (BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge, Ty::Int, Ty::Int)
                    | (BinOp::And | BinOp::Or, Ty::Bool, Ty::Bool) => Ok(Ty::Bool),
                    (BinOp::Eq | BinOp::Ne, l, r) if l == r && matches!(l, Ty::Int | Ty::Bool) => {
                        Ok(Ty::Bool)
                    }
                    _ => Err(format!(
                        "`{}` is applied to what it does not take",
                        op.symbol()
                    )),
                }
            }
            Expr::Call { callee, args, .. } => self.call(callee, args),
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                if self.expr(cond)? != Ty::Bool {
                    return Err("an `if` asks a question that is not a `Bool`".to_string());
                }
                let then = self.block(then_block)?;
                let Some(other) = else_branch else {
                    return Ok(Ty::Unit);
                };
                let other = self.expr(other)?;
                match (then, other) {
                    (a, b) if a == b => Ok(a),
                    (Ty::Never, b) => Ok(b),
                    (a, Ty::Never) => Ok(a),
                    _ => Err("the branches of an `if` give different kinds of value".to_string()),
                }
            }
            Expr::Block { block, .. } => self.block(block),
            Expr::While { cond, body, .. } => {
                if self.expr(cond)? != Ty::Bool {
                    return Err("a `while` asks a question that is not a `Bool`".to_string());
                }
                self.loops += 1;
                let body = self.block(body);
                self.loops -= 1;
                body.map(|_| Ty::Unit)
            }
            Expr::Return { value, .. } => {
                let given = match value {
                    Some(value) => self.expr(value)?,
                    None => Ty::Unit,
                };
                if given == self.ret || given == Ty::Never {
                    Ok(Ty::Never)
                } else {
                    Err(format!(
                        "it returns {} where it declares {}",
                        given.named(),
                        self.ret.named()
                    ))
                }
            }
            Expr::Break { .. } | Expr::Continue { .. } if self.loops > 0 => Ok(Ty::Never),
            other => Err(format!(
                "it uses {}, which is not compiled yet",
                construct(other)
            )),
        }
    }
}

/// What a construct outside the integer core is, in words.
fn construct(expr: &Expr) -> &'static str {
    match expr {
        Expr::Field { .. } => "a field or a namespace",
        Expr::Try { .. } => "`?`",
        Expr::List { .. } => "a list",
        Expr::Match { .. } => "`match`",
        Expr::For { .. } => "`for`",
        Expr::Record { .. } => "a record",
        Expr::Handle { .. } => "a handler",
        Expr::As { .. } => "`as`",
        Expr::Grant { .. } => "`grant`",
        Expr::Closure { .. } => "a function literal",
        Expr::Break { .. } | Expr::Continue { .. } => "`break` or `continue` outside a loop",
        _ => "a construct the core does not have",
    }
}

/// A local of compiled code: its Cranelift variable; whether it is a `var` — which, in
/// the general mode, owns its slot of the heap; and whether it is declared authority, a
/// capability or a principal, whose operations compiled code asks the run for.
#[derive(Clone, Copy)]
struct Local {
    var: Variable,
    mutable: bool,
    authority: bool,
}

/// Lowering a body that the walk above admitted into Cranelift's IR. Every value is a
/// 64-bit integer: a `Bool` is 0 or 1.
struct Lower<'f, 'm> {
    b: FunctionBuilder<'f>,
    frame: Option<cranelift_codegen::ir::Value>,
    scopes: Vec<HashMap<String, Local>>,
    /// For each loop being lowered, its head and its exit.
    loops: Vec<(cranelift_codegen::ir::Block, cranelift_codegen::ir::Block)>,
    refs: HashMap<String, FuncRef>,
    ids: &'m HashMap<&'m str, FuncId>,
    modes: &'m HashMap<&'m str, Mode>,
    jit: &'m mut JITModule,
    spans: &'m mut Vec<Span>,
    /// The runtime's functions, for the general mode.
    rt_ids: &'m HashMap<&'static str, FuncId>,
    rt_refs: HashMap<&'static str, FuncRef>,
    tables: &'m mut general::Tables,
    program: &'m general::Program<'m>,
    /// Where the heap stood when a function in the general mode began.
    mark: Option<IrValue>,
}

type IrValue = cranelift_codegen::ir::Value;

impl Lower<'_, '_> {
    /// Begin a function: its entry block, its frame, and its bit set to say it ran.
    /// Its parameters, the frame first.
    fn enter(&mut self, bit: usize) -> Vec<IrValue> {
        let entry = self.b.create_block();
        self.b.append_block_params_for_function_params(entry);
        self.b.switch_to_block(entry);
        self.b.seal_block(entry);
        let given: Vec<IrValue> = self.b.block_params(entry).to_vec();
        self.frame = Some(given[0]);
        // Say this function ran: set its bit.
        let words = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), given[0], RAN);
        let offset = i32::try_from(bit / 64 * 8).unwrap_or(i32::MAX);
        let word = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), words, offset);
        let mask = i64::from_ne_bytes((1u64 << (bit % 64)).to_ne_bytes());
        let word = self.b.ins().bor_imm_s(word, mask);
        self.b
            .ins()
            .store(MemFlagsData::trusted(), word, words, offset);
        given
    }

    fn function(&mut self, s: &Shape, bit: usize) {
        let given = self.enter(bit);
        let mut scope = HashMap::new();
        for (param, value) in s.sig.params.iter().zip(&given[1..]) {
            let var = self.b.declare_var(types::I64);
            self.b.def_var(var, *value);
            scope.insert(
                param.name.text.clone(),
                Local {
                    var,
                    mutable: param.mutable,
                    authority: false,
                },
            );
        }
        self.scopes.push(scope);
        let value = self.block(s.body);
        self.b.ins().return_(&[value]);
        self.scopes.pop();
    }

    fn frame(&self) -> IrValue {
        self.frame.expect("the frame is the first parameter")
    }

    fn zero(&mut self) -> IrValue {
        self.b.ins().iconst(types::I64, 0)
    }

    /// Continue in a block nothing reaches: what follows a `return`, `break`, or
    /// `continue` in the same block has to be somewhere.
    fn unreachable(&mut self) -> IrValue {
        let after = self.b.create_block();
        self.b.switch_to_block(after);
        self.b.seal_block(after);
        self.zero()
    }

    /// Where a failure happened, as an index the frame can hold.
    fn place(&mut self, span: Span) -> i64 {
        self.spans.push(span);
        i64::try_from(self.spans.len() - 1).unwrap_or(i64::MAX)
    }

    /// Stop the run when `flag` is set: say why and where in the frame, and return.
    fn fail_if(&mut self, flag: IrValue, why: i64, span: Span) {
        let at = self.place(span);
        let fail = self.b.create_block();
        let go_on = self.b.create_block();
        self.b.ins().brif(flag, fail, &[], go_on, &[]);
        self.b.seal_block(fail);
        self.b.seal_block(go_on);
        self.b.switch_to_block(fail);
        let frame = self.frame();
        let why = self.b.ins().iconst(types::I64, why);
        let at = self.b.ins().iconst(types::I64, at);
        self.b
            .ins()
            .store(MemFlagsData::trusted(), why, frame, FAILURE);
        self.b.ins().store(MemFlagsData::trusted(), at, frame, AT);
        let zero = self.zero();
        self.b.ins().return_(&[zero]);
        self.b.switch_to_block(go_on);
    }

    /// Spend one step, stopping the run if there are none left.
    fn step(&mut self, span: Span) {
        let frame = self.frame();
        let left = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), frame, STEPS);
        let left = self.b.ins().iadd_imm_s(left, -1);
        self.b
            .ins()
            .store(MemFlagsData::trusted(), left, frame, STEPS);
        let spent = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, left, 0);
        self.fail_if(spent, OUT_OF_STEPS, span);
    }

    fn local(&self, name: &str) -> Local {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
            .expect("the walk admitted only locals")
    }

    fn block(&mut self, block: &Block) -> IrValue {
        self.scopes.push(HashMap::new());
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        let value = match &block.tail {
            Some(tail) => self.expr(tail),
            None => self.zero(),
        };
        self.scopes.pop();
        value
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let { name, value, .. } => {
                let value = self.expr(value);
                let var = self.b.declare_var(types::I64);
                self.b.def_var(var, value);
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(
                        name.text.clone(),
                        Local {
                            var,
                            mutable: false,
                            authority: false,
                        },
                    );
                }
            }
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => {
                let Expr::Name { ident, .. } = target else {
                    unreachable!("the walk admitted only locals as targets");
                };
                let local = self.local(&ident.text);
                let given = self.expr(value);
                let value = match op {
                    AssignOp::Set => given,
                    AssignOp::Add | AssignOp::Sub => {
                        let had = self.b.use_var(local.var);
                        let op = if *op == AssignOp::Add {
                            BinOp::Add
                        } else {
                            BinOp::Sub
                        };
                        self.arith(op, had, given, *span)
                    }
                };
                self.b.def_var(local.var, value);
            }
            Stmt::Expr { expr, .. } => {
                self.expr(expr);
            }
        }
    }

    fn arith(&mut self, op: BinOp, l: IrValue, r: IrValue, span: Span) -> IrValue {
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let (value, overflowed, why) = match op {
                    BinOp::Add => {
                        let (v, o) = self.b.ins().sadd_overflow(l, r);
                        (v, o, ADD)
                    }
                    BinOp::Sub => {
                        let (v, o) = self.b.ins().ssub_overflow(l, r);
                        (v, o, SUB)
                    }
                    _ => {
                        let (v, o) = self.b.ins().smul_overflow(l, r);
                        (v, o, MUL)
                    }
                };
                self.fail_if(overflowed, why, span);
                value
            }
            _ => {
                let zero = self.b.ins().icmp_imm_s(IntCC::Equal, r, 0);
                self.fail_if(zero, DIVISION_BY_ZERO, span);
                let least = self.b.ins().icmp_imm_s(IntCC::Equal, l, i64::MIN);
                let minus_one = self.b.ins().icmp_imm_s(IntCC::Equal, r, -1);
                let both = self.b.ins().band(least, minus_one);
                let why = if op == BinOp::Div { DIV } else { REM };
                self.fail_if(both, why, span);
                if op == BinOp::Div {
                    self.b.ins().sdiv(l, r)
                } else {
                    self.b.ins().srem(l, r)
                }
            }
        }
    }

    fn compare(&mut self, cc: IntCC, l: IrValue, r: IrValue) -> IrValue {
        let flag = self.b.ins().icmp(cc, l, r);
        self.b.ins().uextend(types::I64, flag)
    }

    /// `a && b`, `a || b`: the right side is evaluated only when it decides.
    fn short_circuit(&mut self, and: bool, lhs: &Expr, rhs: &Expr) -> IrValue {
        let left = self.expr(lhs);
        let right = self.b.create_block();
        let done = self.b.create_block();
        self.b.append_block_param(done, types::I64);
        let decided = [BlockArg::Value(left)];
        if and {
            self.b.ins().brif(left, right, &[], done, &decided);
        } else {
            self.b.ins().brif(left, done, &decided, right, &[]);
        }
        self.b.seal_block(right);
        self.b.switch_to_block(right);
        let value = self.expr(rhs);
        self.b.ins().jump(done, &[BlockArg::Value(value)]);
        self.b.seal_block(done);
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// `if`, as a value: both branches meet in a block that takes the one taken.
    fn branch(&mut self, cond: &Expr, then_block: &Block, else_branch: Option<&Expr>) -> IrValue {
        let question = self.expr(cond);
        let then = self.b.create_block();
        let other = self.b.create_block();
        let done = self.b.create_block();
        self.b.append_block_param(done, types::I64);
        self.b.ins().brif(question, then, &[], other, &[]);
        self.b.seal_block(then);
        self.b.seal_block(other);
        self.b.switch_to_block(then);
        let value = self.block(then_block);
        self.b.ins().jump(done, &[BlockArg::Value(value)]);
        self.b.switch_to_block(other);
        let value = match else_branch {
            Some(branch) => self.expr(branch),
            None => self.zero(),
        };
        self.b.ins().jump(done, &[BlockArg::Value(value)]);
        self.b.seal_block(done);
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// `while`: a head that spends a step and asks, a body, and an exit.
    fn repeat(&mut self, cond: &Expr, body: &Block, span: Span) -> IrValue {
        let head = self.b.create_block();
        let inside = self.b.create_block();
        let exit = self.b.create_block();
        self.b.ins().jump(head, &[]);
        self.b.switch_to_block(head);
        self.step(span);
        let question = self.expr(cond);
        self.b.ins().brif(question, inside, &[], exit, &[]);
        self.b.seal_block(inside);
        self.b.switch_to_block(inside);
        self.loops.push((head, exit));
        self.block(body);
        self.loops.pop();
        self.b.ins().jump(head, &[]);
        self.b.seal_block(head);
        self.b.seal_block(exit);
        self.b.switch_to_block(exit);
        self.zero()
    }

    fn expr(&mut self, expr: &Expr) -> IrValue {
        match expr {
            Expr::Lit { value, .. } => match value {
                Lit::Int { text } => {
                    let n = text.parse::<i64>().expect("the walk admitted it");
                    self.b.ins().iconst(types::I64, n)
                }
                Lit::Bool { value } => self.b.ins().iconst(types::I64, i64::from(*value)),
                _ => unreachable!("the walk admitted only numbers and `Bool`s"),
            },
            Expr::Name { ident, .. } => {
                let local = self.local(&ident.text);
                self.b.use_var(local.var)
            }
            Expr::Unary { op, expr, span } => {
                let value = self.expr(expr);
                if *op == UnOp::Not {
                    return self.b.ins().bxor_imm_s(value, 1);
                }
                let least = self.b.ins().icmp_imm_s(IntCC::Equal, value, i64::MIN);
                self.fail_if(least, NEG, *span);
                self.b.ins().ineg(value)
            }
            Expr::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
                ..
            } => self.short_circuit(*op == BinOp::And, lhs, rhs),
            Expr::Binary { op, lhs, rhs, span } => {
                let (l, r) = (self.expr(lhs), self.expr(rhs));
                let cc = match op {
                    BinOp::Eq => IntCC::Equal,
                    BinOp::Ne => IntCC::NotEqual,
                    BinOp::Lt => IntCC::SignedLessThan,
                    BinOp::Gt => IntCC::SignedGreaterThan,
                    BinOp::Le => IntCC::SignedLessThanOrEqual,
                    BinOp::Ge => IntCC::SignedGreaterThanOrEqual,
                    _ => return self.arith(*op, l, r, *span),
                };
                self.compare(cc, l, r)
            }
            Expr::Call { callee, args, span } => self.call(callee, args, *span),
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => self.branch(cond, then_block, else_branch.as_deref()),
            Expr::Block { block, .. } => self.block(block),
            Expr::While { cond, body, span } => self.repeat(cond, body, *span),
            Expr::Return { value, .. } => {
                let value = match value {
                    Some(value) => self.expr(value),
                    None => self.zero(),
                };
                self.b.ins().return_(&[value]);
                self.unreachable()
            }
            Expr::Break { .. } => {
                let (_, exit) = *self.loops.last().expect("the walk admitted it in a loop");
                self.b.ins().jump(exit, &[]);
                self.unreachable()
            }
            Expr::Continue { .. } => {
                let (head, _) = *self.loops.last().expect("the walk admitted it in a loop");
                self.b.ins().jump(head, &[]);
                self.unreachable()
            }
            _ => unreachable!("the walk admitted nothing else"),
        }
    }

    /// A call of a compiled function: one step, one level deeper, and back with its
    /// failure, if it failed.
    fn call(&mut self, callee: &Expr, args: &[wyrd_syntax::ast::Arg], span: Span) -> IrValue {
        let Expr::Name { ident, .. } = callee else {
            unreachable!("the walk admitted only calls by name");
        };
        let mut given = Vec::with_capacity(args.len());
        for arg in args {
            given.push(self.expr(&arg.value));
        }
        self.call_compiled(&ident.text, given, span)
    }

    /// A call of a compiled function: one step, one level deeper, and back with its
    /// failure, if it failed.
    fn call_compiled(&mut self, name: &str, args: Vec<IrValue>, span: Span) -> IrValue {
        let frame = self.frame();
        let mut given = vec![frame];
        given.extend(args);
        let depth = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), frame, DEPTH);
        let deeper = self.b.ins().iadd_imm_s(depth, 1);
        let limit = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), frame, DEPTH_LIMIT);
        let too_deep = self.b.ins().icmp(IntCC::SignedGreaterThan, deeper, limit);
        self.fail_if(too_deep, TOO_DEEP, span);
        self.step(span);
        self.b
            .ins()
            .store(MemFlagsData::trusted(), deeper, frame, DEPTH);
        let reference = self.reference(name);
        let call = self.b.ins().call(reference, &given);
        let value = self.b.inst_results(call)[0];
        self.b
            .ins()
            .store(MemFlagsData::trusted(), depth, frame, DEPTH);
        self.back_if_failed();
        value
    }

    /// Go back to the caller, with nothing, if the frame says the call failed.
    fn back_if_failed(&mut self) {
        let frame = self.frame();
        let failure = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::trusted(), frame, FAILURE);
        let failed = self.b.ins().icmp_imm_s(IntCC::NotEqual, failure, 0);
        let back = self.b.create_block();
        let go_on = self.b.create_block();
        self.b.ins().brif(failed, back, &[], go_on, &[]);
        self.b.seal_block(back);
        self.b.seal_block(go_on);
        self.b.switch_to_block(back);
        let zero = self.zero();
        self.b.ins().return_(&[zero]);
        self.b.switch_to_block(go_on);
    }

    fn reference(&mut self, name: &str) -> FuncRef {
        if let Some(found) = self.refs.get(name) {
            return *found;
        }
        debug_assert!(self.modes.contains_key(name));
        let id = self.ids[name];
        let found = self.jit.declare_func_in_func(id, self.b.func);
        self.refs.insert(name.to_string(), found);
        found
    }
}

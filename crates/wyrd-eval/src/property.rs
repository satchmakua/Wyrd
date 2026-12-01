//! Property tests for contracts (§11.1's deep tier, M27, ADR-0028).
//!
//! A function's `requires` says what it may be given, and its `ensures` what it gives
//! back. [`test_module`] runs each function that states a contract on inputs generated
//! from its parameters' declared types. It keeps the inputs the `requires` admits,
//! calls the function, and checks each `ensures` on what the call gave back. A call that
//! stops on an input its `requires` admits fails the contract too: the function did not
//! give back. Whatever fails is shrunk to a smallest input that still fails.
//!
//! Generation is seeded and portable ([`SplitMix64`]), and each function draws from its
//! own seed, so a run's inputs are the same on every machine, and a counterexample
//! comes back from the same seed. Only a function that performs no effects is run: one
//! that would reach the world, or draw randomness or the time, is reported as not run,
//! with why. Nothing here is a proof. A contract that held at a hundred inputs is
//! reported as exactly that (§11.1's honesty requirement).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use wyrd_syntax::ast::{Expr, Field, FnBody, FnSig, Item, Module, Type, Variant};
use wyrd_syntax::Span;

use crate::effects::SplitMix64;
use crate::host::NoWorld;
use crate::value::{EvalError, Key, RuntimeError, Value};
use crate::{
    Flow, Interpreter, RunConfig, Scope, MAX_STACK, MIN_STACK, STACK_MARGIN, STACK_PER_CALL,
};

/// How many inputs a contract is tested at, unless the caller says otherwise.
pub const DEFAULT_CASES: u32 = 100;
/// The evaluation steps one case may take: its `requires`, the call, and its
/// `ensures`. A call that does not finish within them fails, as one that stops does.
pub const CASE_STEPS: u64 = 1_000_000;
/// How many inputs are drawn for each case asked for, before a `requires` that admits
/// few of them is given up on.
const DRAWS_PER_CASE: u32 = 20;
/// The most runs a shrink may take.
const SHRINK_RUNS: u32 = 1_000;
/// The largest generator size: numbers within it, collections a fraction of it.
const MAX_SIZE: u32 = 100;
/// How deep a generated value nests before every part of it is the smallest it can be,
/// so a recursive type ends.
const DEPTH: u32 = 3;
/// The most elements a generated list, map, or text has.
const MAX_LENGTH: u32 = 8;

/// How a module's contracts are tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestConfig {
    /// How many inputs each function's `requires` should admit.
    pub cases: u32,
    /// The seed every function's inputs are drawn from.
    pub seed: u64,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self {
            cases: DEFAULT_CASES,
            seed: 0,
        }
    }
}

/// What testing one function's contract came to.
#[derive(Clone, Debug)]
pub struct Tested {
    /// The function's name.
    pub function: String,
    /// Where it is declared.
    pub span: Span,
    /// How many `requires` and `ensures` clauses it states.
    pub requires: usize,
    /// How many `ensures` clauses it states.
    pub ensures: usize,
    /// What testing it came to.
    pub outcome: Outcome,
}

/// Whether a contract held.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// Not run, and why: it performs effects, takes what cannot be generated, is not
    /// written yet, or its `requires` admitted none of the inputs drawn.
    NotRun(String),
    /// Every `ensures` held, and the call gave back, at each of `cases` inputs the
    /// `requires` admitted, out of `drawn` generated.
    Held {
        /// The inputs the `requires` admitted.
        cases: u32,
        /// The inputs generated.
        drawn: u32,
    },
    /// It failed at an input: the smallest found that still fails.
    Failed(Box<Failed>),
}

/// A contract that failed, and the input it failed at.
#[derive(Clone, Debug)]
pub struct Failed {
    /// The admitted inputs it held at before this one.
    pub passed: u32,
    /// The input, shrunk: each parameter's name, and the value it was given.
    pub counterexample: Vec<(String, Value)>,
    /// How many smaller failing inputs were taken on the way to it.
    pub shrinks: u32,
    /// How it failed.
    pub how: Failing,
}

/// How a contract failed.
#[derive(Clone, Debug)]
pub enum Failing {
    /// An `ensures` clause gave back `false`: its place among the `ensures`, and what
    /// the call gave back.
    Broken {
        /// Its place among the `ensures`.
        clause: usize,
        /// What the call gave back.
        result: Value,
    },
    /// The call stopped on an input its `requires` admits.
    Stopped(RuntimeError),
    /// A clause stopped, or gave back something other than a `Bool`: an `ensures`, or a
    /// `requires`, by its place among them.
    Clause {
        /// Whether the clause is an `ensures`, rather than a `requires`.
        ensures: bool,
        /// Its place among them.
        clause: usize,
        /// What stopped it.
        error: RuntimeError,
    },
}

/// Property-test every function in `module` that states a contract, in source order.
/// A module the checker rejects should not be tested: its rows say nothing.
#[must_use]
pub fn test_module(module: &Module, config: TestConfig) -> Vec<Tested> {
    let checked = wyrd_check::check_module(module);
    let defaults = RunConfig::default();
    let stack = defaults
        .depth_limit
        .saturating_mul(STACK_PER_CALL)
        .clamp(MIN_STACK, MAX_STACK);
    let work = || {
        let types = Types::of(module);
        module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Fn {
                    sig, body, span, ..
                } if !sig.requires.is_empty() || !sig.ensures.is_empty() => {
                    let row = checked
                        .effects_of(&sig.name.text)
                        .map(wyrd_check::EffectRow::to_vec);
                    let outcome = Tester {
                        module,
                        sig,
                        types: &types,
                        stack,
                    }
                    .test(body, row, config);
                    Some(Tested {
                        function: sig.name.text.clone(),
                        span: *span,
                        requires: sig.requires.len(),
                        ensures: sig.ensures.len(),
                        outcome,
                    })
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // As a run does: on a thread with a stack sized for the depth a call may reach, and
    // on the caller's own thread where there are no threads (M23).
    #[cfg(target_family = "wasm")]
    return work();
    #[cfg(not(target_family = "wasm"))]
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("wyrd-test".into())
            .stack_size(stack)
            .spawn_scoped(scope, work)
            .ok()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default()
    })
}

/// One function's test.
struct Tester<'m, 't> {
    module: &'m Module,
    sig: &'m FnSig,
    types: &'t Types<'m>,
    stack: usize,
}

/// What one input came to.
enum Case {
    /// The `requires` turned it away.
    NotAdmitted,
    Held,
    Failed(Failing),
}

impl Tester<'_, '_> {
    fn test(&self, body: &FnBody, row: Option<Vec<String>>, config: TestConfig) -> Outcome {
        if !matches!(body, FnBody::Block { .. }) {
            return Outcome::NotRun("it is a hole: there is no body to run".to_string());
        }
        match row {
            Some(row) if !row.is_empty() => {
                return Outcome::NotRun(format!(
                    "it performs effects (`uses {{ {} }}`), and a property test runs only \
                     what performs none",
                    row.join(", ")
                ));
            }
            _ => {}
        }
        let mut params = Vec::with_capacity(self.sig.params.len());
        for param in &self.sig.params {
            let Some(ty) = &param.ty else {
                return Outcome::NotRun(format!(
                    "`{}` has no declared type to generate values of",
                    param.name.text
                ));
            };
            if let Some(why) = self.types.ungenerable(ty, &mut Vec::new()) {
                return Outcome::NotRun(format!("`{}`: {why}", param.name.text));
            }
            params.push(ty);
        }
        // A function's inputs come from its own seed, so adding a function to the module
        // changes no other function's.
        let mut rng = SplitMix64::new(config.seed ^ fnv1a(&self.sig.name.text));
        // A function that takes nothing has one input to try.
        let cases = if params.is_empty() {
            1
        } else {
            config.cases.max(1)
        };
        let mut passed = 0;
        let mut drawn = 0;
        while passed < cases && drawn < cases.saturating_mul(DRAWS_PER_CASE) {
            // Sizes grow with the inputs drawn, from the smallest values up: by those
            // drawn, not those admitted, so a `requires` that turns small inputs away
            // still meets larger ones.
            let size = drawn.saturating_mul(MAX_SIZE) / (cases - 1).max(1);
            let size = size.min(MAX_SIZE);
            let args: Vec<Value> = params
                .iter()
                .map(|ty| self.types.generate(ty, &mut rng, size, 0))
                .collect();
            drawn += 1;
            match self.case(&args) {
                Case::NotAdmitted => {}
                Case::Held => passed += 1,
                Case::Failed(how) => {
                    return Outcome::Failed(Box::new(self.shrink(&params, args, how, passed)));
                }
            }
        }
        if passed == 0 {
            return Outcome::NotRun(format!(
                "its `requires` admitted none of the {drawn} inputs drawn for it"
            ));
        }
        Outcome::Held {
            cases: passed,
            drawn,
        }
    }

    /// Run one input: the `requires`, in order, then the call, then the `ensures`.
    fn case(&self, args: &[Value]) -> Case {
        let mut host = NoWorld;
        let config = RunConfig {
            step_limit: CASE_STEPS,
            // A pure function's row is empty: anything it performs stops it.
            effect_bound: Some(BTreeSet::new()),
            ..RunConfig::default()
        };
        let mut interp = Interpreter::new(self.module, config, &mut host);
        interp.stack_budget = self.stack.saturating_sub(STACK_MARGIN);
        for (index, clause) in self.sig.requires.iter().enumerate() {
            match interp.clause(clause, self.sig, args, None) {
                Ok(Value::Bool { value: true }) => {}
                Ok(Value::Bool { value: false }) => return Case::NotAdmitted,
                Ok(other) => return Case::Failed(not_a_condition(false, index, clause, &other)),
                Err(error) => {
                    return Case::Failed(Failing::Clause {
                        ensures: false,
                        clause: index,
                        error,
                    })
                }
            }
        }
        let result = match interp.call_named(&self.sig.name.text, args.to_vec(), self.sig.span) {
            Ok(value) => value,
            Err(flow) => return Case::Failed(Failing::Stopped(stopped(flow, self.sig.span))),
        };
        for (index, clause) in self.sig.ensures.iter().enumerate() {
            match interp.clause(clause, self.sig, args, Some(&result)) {
                Ok(Value::Bool { value: true }) => {}
                Ok(Value::Bool { value: false }) => {
                    return Case::Failed(Failing::Broken {
                        clause: index,
                        result,
                    })
                }
                Ok(other) => return Case::Failed(not_a_condition(true, index, clause, &other)),
                Err(error) => {
                    return Case::Failed(Failing::Clause {
                        ensures: true,
                        clause: index,
                        error,
                    })
                }
            }
        }
        Case::Held
    }

    /// The smallest input found that still fails, from `args`: each parameter's value
    /// replaced by a simpler one in turn, wherever the contract still fails with it,
    /// until no simpler one does or the runs are spent.
    fn shrink(
        &self,
        params: &[&Type],
        mut args: Vec<Value>,
        mut how: Failing,
        passed: u32,
    ) -> Failed {
        let mut runs = 0;
        let mut shrinks = 0;
        'smaller: loop {
            for index in 0..args.len() {
                for candidate in self.types.shrink(params[index], &args[index]) {
                    if runs >= SHRINK_RUNS {
                        break 'smaller;
                    }
                    runs += 1;
                    let mut next = args.clone();
                    next[index] = candidate;
                    if let Case::Failed(failing) = self.case(&next) {
                        args = next;
                        how = failing;
                        shrinks += 1;
                        continue 'smaller;
                    }
                }
            }
            break;
        }
        let counterexample = self
            .sig
            .params
            .iter()
            .map(|param| param.name.text.clone())
            .zip(args)
            .collect();
        Failed {
            passed,
            counterexample,
            shrinks,
            how,
        }
    }
}

/// A clause that gave back something other than a `Bool`.
fn not_a_condition(ensures: bool, clause: usize, written: &Expr, value: &Value) -> Failing {
    Failing::Clause {
        ensures,
        clause,
        error: RuntimeError::new(
            EvalError::Other(format!(
                "the clause gave back {}, where a contract needs a `Bool`",
                value.written()
            )),
            written.span(),
        ),
    }
}

/// What stopped a call or a clause, as a runtime error.
fn stopped(flow: Flow, at: Span) -> RuntimeError {
    match flow {
        Flow::Fail(error) => error,
        Flow::Return(_) | Flow::Break | Flow::Continue | Flow::Abort { .. } => RuntimeError::new(
            EvalError::Other("control flow escaped the contract".to_string()),
            at,
        ),
    }
}

/// FNV-1a over a name: a portable, fixed hash, so a function's seed is the same on
/// every machine and in every release.
fn fnv1a(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

impl<'a> crate::Interpreter<'a> {
    /// A contract clause of `sig`, evaluated with its parameters bound to `args`, and
    /// `result` to what the call gave back, once it has given one. A clause sees what
    /// the function's body would see at its start: its parameters and the module.
    fn clause(
        &mut self,
        clause: &'a Expr,
        sig: &FnSig,
        args: &[Value],
        result: Option<&Value>,
    ) -> Result<Value, RuntimeError> {
        let mut frame: Scope = sig
            .params
            .iter()
            .map(|param| param.name.text.clone())
            .zip(args.iter().cloned())
            .collect();
        if let Some(result) = result {
            frame.insert("result".to_string(), result.clone());
        }
        let saved = std::mem::replace(&mut self.env, vec![frame]);
        let value = self.eval(clause);
        self.env = saved;
        value.map_err(|flow| stopped(flow, clause.span()))
    }
}

// --- Generating values ------------------------------------------------------------

/// The module's own types, which generation resolves names against.
struct Types<'m> {
    structs: BTreeMap<&'m str, &'m [Field]>,
    enums: BTreeMap<&'m str, &'m [Variant]>,
}

/// A written type, as generation sees it.
enum Shape<'t> {
    Unit,
    Bool,
    Int,
    Float,
    Str,
    List(&'t Type),
    Map(&'t Type, &'t Type),
    Option(&'t Type),
    Result(&'t Type, &'t Type),
    Record(&'t str),
    Enum(&'t str),
    /// Not a type values can be generated of, and why.
    Not(String),
}

/// Ordinary characters, and a few that test how text is handled: an accent, a
/// character from a script with no case, an emoji, a quote, a backslash, a newline.
const ALPHABET: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 -_.,";
const UNUSUAL: [char; 7] = ['é', '日', '🙂', '"', '\\', '\n', '\t'];

impl<'m> Types<'m> {
    fn of(module: &'m Module) -> Self {
        let mut types = Types {
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
        };
        for item in &module.items {
            match item {
                Item::Struct { name, fields, .. } => {
                    types.structs.entry(name.text.as_str()).or_insert(fields);
                }
                Item::Enum { name, variants, .. } => {
                    types.enums.entry(name.text.as_str()).or_insert(variants);
                }
                _ => {}
            }
        }
        types
    }

    /// What a written type is to generation.
    fn shape<'t>(&self, ty: &'t Type) -> Shape<'t> {
        let (path, args) = match ty {
            Type::Ref { inner, .. } => return self.shape(inner),
            Type::Named { path, args, .. } => (path, args.as_slice()),
        };
        let written = path.dotted();
        let [name] = path.segments.as_slice() else {
            return Shape::Not(format!("`{written}` names a type of another module"));
        };
        let name = name.text.as_str();
        match (name, args) {
            ("Unit", []) => Shape::Unit,
            ("Bool", []) => Shape::Bool,
            ("Int", []) => Shape::Int,
            ("Float", []) => Shape::Float,
            ("Str", []) => Shape::Str,
            ("List", [item]) => Shape::List(item),
            ("Map", [key, value]) => Shape::Map(key, value),
            ("Option", [inner]) => Shape::Option(inner),
            ("Result", [ok, err]) => Shape::Result(ok, err),
            ("List" | "Map" | "Option" | "Result", _) => Shape::Not(format!(
                "`{}` does not say what it holds",
                wyrd_syntax::format::format_type(ty)
            )),
            (name, []) if self.structs.contains_key(name) => Shape::Record(name),
            (name, []) if self.enums.contains_key(name) => Shape::Enum(name),
            (name, _) if wyrd_check::prelude::capability(name).is_some() => Shape::Not(format!(
                "`{name}` is a capability, and authority is not made up for a test"
            )),
            ("Principal", _) => {
                Shape::Not("a principal is minted by the run, not made up for a test".to_string())
            }
            (name, _) => Shape::Not(format!(
                "`{name}` is not a type this module declares or the prelude generates"
            )),
        }
    }

    /// Why values of `ty` cannot be generated, if they cannot: a type that is not one
    /// generation knows, a map keyed by what cannot be a key, or a type whose every
    /// value holds another of itself. `open` holds the declared types being looked
    /// into.
    fn ungenerable(&self, ty: &Type, open: &mut Vec<String>) -> Option<String> {
        match self.shape(ty) {
            Shape::Not(why) => Some(why),
            Shape::Unit | Shape::Bool | Shape::Int | Shape::Float | Shape::Str => None,
            Shape::List(item) | Shape::Option(item) => self.ungenerable(item, open),
            Shape::Map(key, value) => {
                if !matches!(self.shape(key), Shape::Int | Shape::Str | Shape::Bool) {
                    return Some(
                        "a map's keys are numbers, text, or `Bool`, to be generated".to_string(),
                    );
                }
                self.ungenerable(value, open)
            }
            Shape::Result(ok, err) => self
                .ungenerable(ok, open)
                .or_else(|| self.ungenerable(err, open)),
            Shape::Record(name) => {
                if open.iter().any(|seen| seen == name) {
                    return None;
                }
                open.push(name.to_string());
                let why = self.structs[name]
                    .iter()
                    .find_map(|field| self.ungenerable(&field.ty, open));
                open.pop();
                why.or_else(|| {
                    (!self.finite_record(name, &mut Vec::new())).then(|| {
                        format!("every `{name}` holds another `{name}`, with nothing to end it")
                    })
                })
            }
            Shape::Enum(name) => {
                if self.enums[name].is_empty() {
                    return Some(format!("`{name}` has no cases to generate"));
                }
                if open.iter().any(|seen| seen == name) {
                    return None;
                }
                open.push(name.to_string());
                let why = self.enums[name].iter().find_map(|variant| {
                    variant
                        .payload
                        .iter()
                        .find_map(|ty| self.ungenerable(ty, open))
                });
                open.pop();
                why.or_else(|| {
                    (!self.finite_enum(name, &mut Vec::new())).then(|| {
                        format!(
                            "every case of `{name}` holds another `{name}`, with nothing to end it"
                        )
                    })
                })
            }
        }
    }

    /// Whether a value of `ty` can be finite with the declared types in `open` taken as
    /// not yet built: collections and options can be empty, so they always can.
    fn finite(&self, ty: &Type, open: &mut Vec<String>) -> bool {
        match self.shape(ty) {
            Shape::Record(name) => self.finite_record(name, open),
            Shape::Enum(name) => self.finite_enum(name, open),
            Shape::Result(ok, err) => self.finite(ok, open) || self.finite(err, open),
            Shape::Not(_) => false,
            _ => true,
        }
    }

    fn finite_record(&self, name: &str, open: &mut Vec<String>) -> bool {
        if open.iter().any(|seen| seen == name) {
            return false;
        }
        open.push(name.to_string());
        let finite = self.structs[name]
            .iter()
            .all(|field| self.finite(&field.ty, open));
        open.pop();
        finite
    }

    fn finite_enum(&self, name: &str, open: &mut Vec<String>) -> bool {
        if open.iter().any(|seen| seen == name) {
            return false;
        }
        open.push(name.to_string());
        let finite = self.enums[name]
            .iter()
            .any(|variant| variant.payload.iter().all(|ty| self.finite(ty, open)));
        open.pop();
        finite
    }

    /// A value of `ty`, drawn from `rng`: numbers within `size`, collections up to a
    /// few elements, and, past [`DEPTH`], the smallest value of each part.
    fn generate(&self, ty: &Type, rng: &mut SplitMix64, size: u32, depth: u32) -> Value {
        if depth >= DEPTH {
            return self.smallest(ty, &mut Vec::new());
        }
        let length = |rng: &mut SplitMix64| draw(rng, size.min(MAX_LENGTH) + 1);
        match self.shape(ty) {
            Shape::Unit | Shape::Not(_) => Value::Unit,
            Shape::Bool => Value::bool(draw(rng, 2) == 1),
            Shape::Int => Value::int(int(rng, size)),
            Shape::Float => Value::Float {
                value: float(rng, size),
            },
            Shape::Str => {
                let length = length(rng);
                let alphabet: Vec<char> = ALPHABET.chars().collect();
                let text: String = (0..length)
                    .map(|_| {
                        if draw(rng, 16) == 0 {
                            *pick(rng, &UNUSUAL)
                        } else {
                            *pick(rng, &alphabet)
                        }
                    })
                    .collect();
                Value::str(text)
            }
            Shape::List(item) => {
                let length = length(rng);
                Value::list(
                    (0..length)
                        .map(|_| self.generate(item, rng, size / 2, depth + 1))
                        .collect(),
                )
            }
            Shape::Map(key, value) => {
                let length = length(rng);
                let mut entries = BTreeMap::new();
                for _ in 0..length {
                    let k = self.generate(key, rng, size, depth + 1);
                    if let Some(k) = Key::from_value(&k) {
                        entries.insert(k, self.generate(value, rng, size / 2, depth + 1));
                    }
                }
                Value::map(entries)
            }
            Shape::Option(inner) => {
                if draw(rng, 4) == 0 {
                    Value::none()
                } else {
                    Value::some(self.generate(inner, rng, size, depth + 1))
                }
            }
            Shape::Result(ok, err) => {
                // A side whose values cannot end is never drawn.
                let use_err = draw(rng, 4) == 0 && self.finite(err, &mut Vec::new())
                    || !self.finite(ok, &mut Vec::new());
                if use_err {
                    Value::err(self.generate(err, rng, size, depth + 1))
                } else {
                    Value::ok(self.generate(ok, rng, size, depth + 1))
                }
            }
            Shape::Record(name) => self.record(name, |types, field| {
                types.generate(field, rng, size, depth + 1)
            }),
            Shape::Enum(name) => {
                let variant = pick(rng, self.enums[name]);
                let payload = variant
                    .payload
                    .iter()
                    .map(|ty| self.generate(ty, rng, size, depth + 1))
                    .collect();
                Value::variant(name, &variant.name.text, payload)
            }
        }
    }

    /// A record of the struct `name`, each field made by `field`.
    fn record(&self, name: &str, mut field: impl FnMut(&Self, &Type) -> Value) -> Value {
        let fields = self.structs[name]
            .iter()
            .map(|declared| {
                (
                    Arc::<str>::from(declared.name.text.as_str()),
                    field(self, &declared.ty),
                )
            })
            .collect();
        Value::Record {
            name: Arc::from(name),
            fields: Arc::new(fields),
        }
    }

    /// The simplest value of `ty`: zero, empty, `None`, `false`, the first case that can
    /// end. Where shrinking heads, and what a part is past [`DEPTH`].
    fn smallest(&self, ty: &Type, open: &mut Vec<String>) -> Value {
        match self.shape(ty) {
            Shape::Unit | Shape::Not(_) => Value::Unit,
            Shape::Bool => Value::bool(false),
            Shape::Int => Value::int(0),
            Shape::Float => Value::Float { value: 0.0 },
            Shape::Str => Value::str(""),
            Shape::List(_) => Value::list(Vec::new()),
            Shape::Map(..) => Value::map(BTreeMap::new()),
            Shape::Option(_) => Value::none(),
            Shape::Result(ok, err) => {
                if self.finite(ok, open) {
                    Value::ok(self.smallest(ok, open))
                } else {
                    Value::err(self.smallest(err, open))
                }
            }
            Shape::Record(name) => {
                open.push(name.to_string());
                let value = self.record(name, |types, field| types.smallest(field, open));
                open.pop();
                value
            }
            Shape::Enum(name) => {
                let variants = self.enums[name];
                let ends = variants
                    .iter()
                    .find(|variant| variant.payload.iter().all(|ty| self.finite(ty, open)))
                    .unwrap_or(&variants[0]);
                open.push(name.to_string());
                let payload = ends
                    .payload
                    .iter()
                    .map(|ty| self.smallest(ty, open))
                    .collect();
                open.pop();
                Value::variant(name, &ends.name.text, payload)
            }
        }
    }

    /// Simpler values than `value`, a value of `ty`, the simplest first.
    fn shrink(&self, ty: &Type, value: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        match (self.shape(ty), value) {
            (Shape::Int, Value::Int { value: n }) => {
                let n = *n;
                for candidate in [
                    Some(0),
                    n.checked_neg().filter(|_| n < 0),
                    Some(n / 2),
                    Some(n - n.signum()),
                ]
                .into_iter()
                .flatten()
                {
                    if candidate != n && !out.contains(&Value::int(candidate)) {
                        out.push(Value::int(candidate));
                    }
                }
            }
            (Shape::Float, Value::Float { value: f }) => {
                for candidate in [0.0, f.trunc(), f / 2.0] {
                    if (candidate - f).abs() > 1e-9 {
                        out.push(Value::Float { value: candidate });
                    }
                }
            }
            (Shape::Bool, Value::Bool { value: true }) => out.push(Value::bool(false)),
            (Shape::Str, Value::Str { value: text }) => {
                let chars: Vec<char> = text.chars().collect();
                for part in fewer(&chars) {
                    out.push(Value::str(part.into_iter().collect::<String>()));
                }
            }
            (Shape::List(item), Value::List { items }) => {
                for fewer in fewer(items) {
                    out.push(Value::list(fewer));
                }
                for (index, element) in items.iter().enumerate() {
                    for smaller in self.shrink(item, element) {
                        let mut next = (**items).clone();
                        next[index] = smaller;
                        out.push(Value::list(next));
                    }
                }
            }
            (Shape::Map(_, value_ty), Value::Map { entries }) => {
                out = self.shrink_map(value_ty, entries);
            }
            (Shape::Option(inner), Value::Variant { name, payload, .. }) if &**name == "Some" => {
                out.push(Value::none());
                for smaller in self.shrink(inner, &payload[0]) {
                    out.push(Value::some(smaller));
                }
            }
            (Shape::Result(ok, err), Value::Variant { name, payload, .. }) => {
                let (inner, wrap): (&Type, fn(Value) -> Value) = if &**name == "Ok" {
                    (ok, Value::ok)
                } else {
                    (err, Value::err)
                };
                for smaller in self.shrink(inner, &payload[0]) {
                    out.push(wrap(smaller));
                }
            }
            (Shape::Record(record), Value::Record { fields, .. }) => {
                for (index, declared) in self.structs[record].iter().enumerate() {
                    for smaller in self.shrink(&declared.ty, &fields[index].1) {
                        let mut next = (**fields).clone();
                        next[index].1 = smaller;
                        out.push(Value::Record {
                            name: Arc::from(record),
                            fields: Arc::new(next),
                        });
                    }
                }
            }
            (Shape::Enum(owner), Value::Variant { name, payload, .. }) => {
                out = self.shrink_variant(owner, name, payload);
            }
            _ => {}
        }
        out
    }

    /// Smaller maps: none of its entries, each one left out, then each value shrunk.
    fn shrink_map(&self, value_ty: &Type, entries: &BTreeMap<Key, Value>) -> Vec<Value> {
        let mut out = Vec::new();
        let keys: Vec<&Key> = entries.keys().collect();
        if !keys.is_empty() {
            out.push(Value::map(BTreeMap::new()));
        }
        for key in &keys {
            let mut next = entries.clone();
            next.remove(*key);
            out.push(Value::map(next));
        }
        for key in keys {
            for smaller in self.shrink(value_ty, &entries[key]) {
                let mut next = entries.clone();
                next.insert(key.clone(), smaller);
                out.push(Value::map(next));
            }
        }
        out
    }

    /// Simpler cases of the enum `owner` than the case `name`: each earlier one, as small
    /// as it can be, then this case with each of its values shrunk.
    fn shrink_variant(&self, owner: &str, name: &str, payload: &[Value]) -> Vec<Value> {
        let mut out = Vec::new();
        let variants = self.enums[owner];
        let at = variants
            .iter()
            .position(|variant| variant.name.text == name)
            .unwrap_or(0);
        for earlier in &variants[..at] {
            if earlier
                .payload
                .iter()
                .all(|ty| self.finite(ty, &mut Vec::new()))
            {
                let payload = earlier
                    .payload
                    .iter()
                    .map(|ty| self.smallest(ty, &mut Vec::new()))
                    .collect();
                out.push(Value::variant(owner, &earlier.name.text, payload));
            }
        }
        if let Some(declared) = variants.get(at) {
            for (index, ty) in declared.payload.iter().enumerate() {
                for smaller in self.shrink(ty, &payload[index]) {
                    let mut next = payload.to_vec();
                    next[index] = smaller;
                    out.push(Value::variant(owner, name, next));
                }
            }
        }
        out
    }
}

/// Shorter versions of a sequence: empty, each half, then each one with an element left
/// out.
fn fewer<T: Clone + PartialEq>(items: &[T]) -> Vec<Vec<T>> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Vec::new()];
    if items.len() > 1 {
        let half = items.len() / 2;
        out.push(items[..half].to_vec());
        out.push(items[half..].to_vec());
    }
    for index in 0..items.len() {
        let mut next = items.to_vec();
        next.remove(index);
        if !out.contains(&next) {
            out.push(next);
        }
    }
    out
}

/// A number in `[0, bound)`.
fn draw(rng: &mut SplitMix64, bound: u32) -> u32 {
    u32::try_from(rng.next_int(i64::from(bound))).unwrap_or(0)
}

/// One of `items`, which is not empty, drawn from `rng`.
fn pick<'i, T>(rng: &mut SplitMix64, items: &'i [T]) -> &'i T {
    let bound = i64::try_from(items.len()).unwrap_or(i64::MAX);
    let index = usize::try_from(rng.next_int(bound)).unwrap_or(0);
    &items[index]
}

/// An `Int` within `size` of zero, or, one draw in twenty, an edge: zero, one, minus
/// one, or the largest or smallest there is, where arithmetic overflows.
fn int(rng: &mut SplitMix64, size: u32) -> i64 {
    const EDGES: [i64; 5] = [0, 1, -1, i64::MAX, i64::MIN];
    if draw(rng, 20) == 0 {
        return *pick(rng, &EDGES);
    }
    let bound = i64::from(size);
    rng.next_int(2 * bound + 1) - bound
}

/// A `Float` within `size` of zero, to a thousandth, or, one draw in twenty, an edge.
fn float(rng: &mut SplitMix64, size: u32) -> f64 {
    const EDGES: [f64; 5] = [0.0, 1.0, -1.0, 0.5, 1e9];
    if draw(rng, 20) == 0 {
        return *pick(rng, &EDGES);
    }
    let bound = i64::from(size) * 1000;
    #[allow(clippy::cast_precision_loss)]
    let thousandths = (rng.next_int(2 * bound + 1) - bound) as f64;
    thousandths / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_syntax::parse;

    fn tested(source: &str) -> Vec<Tested> {
        let parsed = parse(source);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        let checked = wyrd_check::check_module(&parsed.module);
        assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
        test_module(&parsed.module, TestConfig::default())
    }

    fn one(source: &str) -> Outcome {
        let mut all = tested(source);
        assert_eq!(all.len(), 1, "{all:#?}");
        all.remove(0).outcome
    }

    #[test]
    fn a_contract_that_holds_is_reported_at_the_cases_it_held() {
        let outcome = one("module m
fn clamp(x: Int, lo: Int, hi: Int) -> Int
    requires lo <= hi
    ensures result >= lo && result <= hi
{
    if x < lo { lo } else if x > hi { hi } else { x }
}");
        let Outcome::Held { cases, drawn } = outcome else {
            panic!("{outcome:#?}");
        };
        assert_eq!(cases, DEFAULT_CASES);
        assert!(drawn >= cases, "{drawn}");
    }

    #[test]
    fn a_broken_ensures_is_shrunk_to_a_smallest_counterexample() {
        // The total of a list is not its sum of magnitudes: the smallest list it is
        // wrong for holds one negative number, and the smallest such is minus one.
        let outcome = one("module m
fn magnitude(xs: List[Int]) -> Int
    ensures result >= 0
{
    var total = 0
    for x in xs {
        total += x
    }
    total
}");
        let Outcome::Failed(failed) = outcome else {
            panic!("{outcome:#?}");
        };
        assert_eq!(failed.counterexample.len(), 1);
        assert_eq!(failed.counterexample[0].0, "xs");
        assert_eq!(failed.counterexample[0].1.written(), "[-1]");
        assert!(
            matches!(failed.how, Failing::Broken { clause: 0, ref result } if *result == Value::int(-1)),
            "{:#?}",
            failed.how
        );
    }

    #[test]
    fn a_call_that_stops_on_an_admitted_input_fails_its_contract() {
        // The magnitude of the smallest Int overflows: one of the edges generation
        // draws, a draw in a hundred.
        let parsed = parse(
            "module m
fn magnitude(n: Int) -> Int
    ensures result >= 0
{
    if n < 0 { 0 - n } else { n }
}",
        );
        let outcome = test_module(
            &parsed.module,
            TestConfig {
                cases: 1000,
                seed: 0,
            },
        )
        .remove(0)
        .outcome;
        let Outcome::Failed(failed) = outcome else {
            panic!("{outcome:#?}");
        };
        assert_eq!(failed.counterexample[0].1, Value::int(i64::MIN));
        let Failing::Stopped(error) = &failed.how else {
            panic!("{:#?}", failed.how);
        };
        assert_eq!(error.error.code(), "W3006");
    }

    #[test]
    fn a_requires_keeps_the_inputs_it_does_not_admit_away() {
        // Without its `requires`, `n / d` stops at `d = 0`.
        let outcome = one("module m
fn share(n: Int, d: Int) -> Int
    requires d > 0 && n >= 0
    ensures result <= n
{
    n / d
}");
        assert!(
            matches!(outcome, Outcome::Held { cases: 100, .. }),
            "{outcome:#?}"
        );
    }

    #[test]
    fn records_enums_options_and_maps_are_generated_and_shrunk() {
        let outcome = one("module m
enum Shape { Dot, Square(Int), Pair(Shape, Shape) }
struct Labelled { label: Str, shape: Option[Shape], counts: Map[Str, Int] }
fn sides(l: Labelled) -> Int
    ensures result < 3
{
    match l.shape {
        Some(Shape.Square(n)) -> 4,
        Some(_) -> 1,
        None -> 0,
    }
}");
        let Outcome::Failed(failed) = outcome else {
            panic!("{outcome:#?}");
        };
        // A square has four sides; the smallest label, the smallest square, no counts.
        assert_eq!(
            failed.counterexample[0].1.written(),
            "Labelled { label: \"\", shape: Some(Shape.Square(0)), counts: {} }"
        );
    }

    #[test]
    fn what_cannot_be_run_is_said_and_why() {
        let all = tested(
            "module m
fn roll() -> Int uses { random } ensures result >= 0 { random.next_int(6) }
fn unknown(x) -> Int ensures result >= 0 { 1 }
fn reads(fs: Fs) -> Int ensures result >= 0 { 1 }
fn later(n: Int) -> Int ensures result > n = ???
fn picky(n: Int) -> Int requires n > 1000000000 && n < 2000000000 ensures result > 0 { n }
fn plain(n: Int) -> Int { n }",
        );
        let why: Vec<String> = all
            .iter()
            .map(|t| match &t.outcome {
                Outcome::NotRun(why) => why.clone(),
                other => panic!("{}: {other:#?}", t.function),
            })
            .collect();
        assert_eq!(all.len(), 5, "a function with no contract is not tested");
        assert!(why[0].contains("performs effects"), "{}", why[0]);
        assert!(why[1].contains("no declared type"), "{}", why[1]);
        assert!(why[2].contains("capability"), "{}", why[2]);
        assert!(why[3].contains("hole"), "{}", why[3]);
        assert!(why[4].contains("admitted none"), "{}", why[4]);
    }

    #[test]
    fn the_same_seed_draws_the_same_inputs_and_another_seed_others() {
        let source = "module m
fn small(n: Int) -> Int ensures result < 7 { n }";
        let parsed = parse(source);
        let first = test_module(&parsed.module, TestConfig::default());
        let again = test_module(&parsed.module, TestConfig::default());
        let render = |all: &[Tested]| format!("{:?}", all[0].outcome);
        assert_eq!(render(&first), render(&again));
        let other = test_module(
            &parsed.module,
            TestConfig {
                cases: DEFAULT_CASES,
                seed: 1,
            },
        );
        // Either way the counterexample, shrunk, is the one value that breaks it.
        for all in [&first, &other] {
            let Outcome::Failed(failed) = &all[0].outcome else {
                panic!("{:#?}", all[0].outcome);
            };
            assert_eq!(failed.counterexample[0].1, Value::int(7));
        }
    }
}

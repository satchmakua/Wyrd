//! Values beyond numbers in compiled code (M20.5).
//!
//! A function outside the integer core can still compile, if it performs no effects:
//! every value it holds is a handle — an index into a heap the call owns, of the
//! interpreter's own `Value`s — and every operation on one is a call into this runtime,
//! which does it with the interpreter's own pure operations (`wyrd_eval::pure`). So a
//! value comes out of compiled code as it would have come out of the interpreter.
//!
//! When an operation fails — a value of the wrong kind, a method the value does not
//! have, a field it lacks, no arm that matches — the runtime does not build the
//! diagnostic. It marks the frame, the call unwinds, and the run calls the function again
//! on the interpreter, which meets the same failure and reports it in full, with its
//! repair: the function performs no effects, so running it again changes nothing but
//! the time it takes.
//!
//! Memory is bounded the way the interpreter's is. A function marks the heap as it
//! starts and gives back only its result when it returns; each turn of a loop truncates
//! what the turn before allocated. A mutable local owns its own slot, which assignment
//! copies into, so state carried across turns lives below the loop's mark.
//!
//! What compiled code does not do itself, it asks the run for (M20.6): an effect, an
//! operation on a capability or a principal, a call of a function that did not compile
//! or of a function value, a function literal, a method that takes a function. The
//! runtime hands the run the expression, by where it is, with every local in scope, the
//! compiled functions on the way to it, and the ones that ran since it last asked; the
//! interpreter evaluates the expression there exactly as it would have, and its value
//! comes back as a handle. An expression asked for writes no local and does not leave
//! itself, so nothing compiled code holds changes behind it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cranelift_codegen::ir::{condcodes::IntCC, types, BlockArg, FuncRef, InstBuilder};
use cranelift_module::Module as _;
use wyrd_check::prelude;
use wyrd_eval::{pure, value, Answer, Back, Site, Value};
use wyrd_syntax::ast::{
    Arg, Arm, AssignOp, BinOp, Block, Expr, FnSig, Ident, Item, Module, Param, Pattern, Stmt, Type,
    UnOp,
};
use wyrd_syntax::Span;

use crate::{Frame, IrValue, Local, Lower, Mode, INTERPRET, LEFT};

// --- What the module declares ---------------------------------------------------------

/// The declarations compiled code needs: each enum's variants and their payload
/// arity, each struct's fields in order, every function's name, and the capabilities
/// the module declares.
pub(crate) struct Program<'a> {
    pub(crate) enums: HashMap<&'a str, Vec<(&'a str, usize)>>,
    pub(crate) structs: HashMap<&'a str, Vec<&'a str>>,
    pub(crate) functions: HashSet<&'a str>,
    pub(crate) capabilities: HashSet<&'a str>,
}

impl<'a> Program<'a> {
    pub(crate) fn of(module: &'a Module) -> Self {
        let mut program = Program {
            enums: HashMap::new(),
            structs: HashMap::new(),
            functions: HashSet::new(),
            capabilities: HashSet::new(),
        };
        for item in &module.items {
            match item {
                Item::Enum { name, variants, .. } => {
                    let each = variants
                        .iter()
                        .map(|v| (v.name.text.as_str(), v.payload.len()))
                        .collect();
                    program.enums.insert(name.text.as_str(), each);
                }
                Item::Struct { name, fields, .. } => {
                    let each = fields.iter().map(|f| f.name.text.as_str()).collect();
                    program.structs.insert(name.text.as_str(), each);
                }
                Item::Fn { sig, .. } => {
                    program.functions.insert(sig.name.text.as_str());
                }
                Item::Capability { name, .. } => {
                    program.capabilities.insert(name.text.as_str());
                }
                _ => {}
            }
        }
        program
    }
}

// --- What compiled code refers to by number -------------------------------------------

/// The constants, names, variants, record shapes, and patterns compiled code refers to
/// by number, made when the module is compiled and shared by every call; the expressions
/// it asks the run for; and the compiled functions, in the order of their bits.
#[derive(Debug, Default)]
pub(crate) struct Tables {
    pub(crate) consts: Vec<Value>,
    pub(crate) names: Vec<String>,
    pub(crate) variants: Vec<(String, String)>,
    pub(crate) records: Vec<RecordShape>,
    pub(crate) patterns: Vec<Pattern>,
    pub(crate) sites: Vec<SiteShape>,
    pub(crate) functions: Vec<String>,
    /// How many words the bits of the functions that ran take.
    pub(crate) words: usize,
}

/// An expression compiled code asks the run for: where it is, and the locals in scope
/// there, in the order compiled code gives their values.
#[derive(Debug)]
pub(crate) struct SiteShape {
    pub(crate) at: Span,
    names: Vec<String>,
}

/// A record literal's shape: the struct, the fields it declares in order, and the
/// fields the literal gives, in the order it gives them.
#[derive(Debug)]
pub(crate) struct RecordShape {
    name: String,
    declared: Vec<String>,
    given: Vec<String>,
}

/// A table's next index, as compiled code carries it.
fn index_of(len: usize) -> i64 {
    i64::try_from(len).unwrap_or(i64::MAX)
}

impl Tables {
    fn constant(&mut self, value: Value) -> i64 {
        self.consts.push(value);
        index_of(self.consts.len() - 1)
    }

    fn name(&mut self, name: &str) -> i64 {
        if let Some(found) = self.names.iter().position(|n| n == name) {
            return index_of(found);
        }
        self.names.push(name.to_string());
        index_of(self.names.len() - 1)
    }

    fn variant(&mut self, owner: &str, name: &str) -> i64 {
        self.variants.push((owner.to_string(), name.to_string()));
        index_of(self.variants.len() - 1)
    }

    fn record(&mut self, shape: RecordShape) -> i64 {
        self.records.push(shape);
        index_of(self.records.len() - 1)
    }

    fn pattern(&mut self, pattern: &Pattern) -> i64 {
        self.patterns.push(pattern.clone());
        index_of(self.patterns.len() - 1)
    }

    fn site(&mut self, at: Span, names: Vec<String>) -> i64 {
        self.sites.push(SiteShape { at, names });
        index_of(self.sites.len() - 1)
    }
}

/// The binary operators, by the number compiled code carries for each.
const BINARY: [BinOp; 14] = [
    BinOp::Or,
    BinOp::And,
    BinOp::Eq,
    BinOp::Ne,
    BinOp::Lt,
    BinOp::Gt,
    BinOp::Le,
    BinOp::Ge,
    BinOp::Concat,
    BinOp::Add,
    BinOp::Sub,
    BinOp::Mul,
    BinOp::Div,
    BinOp::Rem,
];

fn binary_number(op: BinOp) -> i64 {
    index_of(BINARY.iter().position(|b| *b == op).unwrap_or(0))
}

// --- The heap a call owns -------------------------------------------------------------

/// The values one call of compiled code holds, by handle; the arguments being gathered
/// for the next operation; what the last pattern bound; the run to ask for what compiled
/// code does not do itself (M20.6); the compiled functions the call is in, outermost
/// first; and the steps it had when it was called or last asked.
pub(crate) struct Heap<'b> {
    values: Vec<Value>,
    args: Vec<Value>,
    bound: Vec<Value>,
    tables: Arc<Tables>,
    back: &'b mut dyn Back,
    calls: Vec<usize>,
    pub(crate) budget: u64,
}

impl<'b> Heap<'b> {
    pub(crate) fn new(tables: Arc<Tables>, back: &'b mut dyn Back, budget: u64) -> Self {
        Heap {
            values: Vec::new(),
            args: Vec::new(),
            bound: Vec::new(),
            tables,
            back,
            calls: Vec::new(),
            budget,
        }
    }

    pub(crate) fn push(&mut self, value: Value) -> i64 {
        self.values.push(value);
        index_of(self.values.len() - 1)
    }

    pub(crate) fn value(&self, handle: i64) -> Option<&Value> {
        self.values.get(usize::try_from(handle).ok()?)
    }

    fn value_mut(&mut self, handle: i64) -> Option<&mut Value> {
        self.values.get_mut(usize::try_from(handle).ok()?)
    }

    /// The last `count` arguments gathered, in the order they were.
    fn take_args(&mut self, count: i64) -> Option<Vec<Value>> {
        let count = usize::try_from(count).ok()?;
        let from = self.args.len().checked_sub(count)?;
        Some(self.args.split_off(from))
    }
}

/// The frame, the heap, and the words of the functions that ran, behind a pointer
/// compiled code passed to the runtime.
#[allow(unsafe_code)]
fn parts<'a>(frame: *mut Frame) -> Option<(&'a mut Frame, &'a mut Heap<'a>, &'a mut [u64])> {
    // SAFETY: compiled code calls the runtime only with the frame pointer it was handed,
    // which points at the `Frame` that `invoke` made and keeps for the whole call. The
    // frame's `heap` is the address of the `Heap` that `invoke` was given and that its
    // caller keeps as long, or 0, which `as_mut` turns into `None`; that heap holds the
    // run it asks for (`back`) for as long as it lives, and nothing here outlives it. The
    // frame's `ran` is the address of the words `invoke` allocated — as many as the
    // tables count, one bit for every compiled function — and keeps until the call
    // returns. Compiled code is paused while a runtime function runs, on the same thread,
    // and touches none of these until it returns; the references made here do not
    // outlive the runtime function that asked for them, and while one is held across a
    // call back into the run, compiled code the run calls meanwhile has a frame, a heap,
    // and words of its own. The frame, the heap, and the words are separate objects, so
    // the three references never alias.
    unsafe {
        let frame = frame.as_mut()?;
        let heap = (frame.heap as *mut Heap<'a>).as_mut()?;
        let words = heap.tables.words;
        let ran = std::slice::from_raw_parts_mut(frame.ran as *mut u64, words);
        Some((frame, heap, ran))
    }
}

/// Run an operation on the call's heap. `None` from it marks the frame for the
/// interpreter, and gives 0; compiled code checks the frame after every operation that
/// can fail.
fn run(frame: *mut Frame, operation: impl FnOnce(&mut Heap<'_>) -> Option<i64>) -> i64 {
    let Some((frame, heap, _)) = parts(frame) else {
        return 0;
    };
    if let Some(value) = operation(heap) {
        value
    } else {
        if frame.failure == 0 {
            frame.failure = INTERPRET;
        }
        0
    }
}

// --- The runtime ----------------------------------------------------------------------

extern "C" fn rt_const(frame: *mut Frame, index: i64) -> i64 {
    run(frame, |heap| {
        let value = heap
            .tables
            .consts
            .get(usize::try_from(index).ok()?)?
            .clone();
        Some(heap.push(value))
    })
}

extern "C" fn rt_int(frame: *mut Frame, n: i64) -> i64 {
    run(frame, |heap| Some(heap.push(Value::int(n))))
}

extern "C" fn rt_bool(frame: *mut Frame, b: i64) -> i64 {
    run(frame, |heap| Some(heap.push(Value::bool(b != 0))))
}

extern "C" fn rt_unit(frame: *mut Frame) -> i64 {
    run(frame, |heap| Some(heap.push(Value::Unit)))
}

extern "C" fn rt_unbox(frame: *mut Frame, handle: i64, kind: i64) -> i64 {
    run(frame, |heap| match (heap.value(handle)?, kind) {
        (Value::Int { value }, 0) => Some(*value),
        (Value::Bool { value }, 1) => Some(i64::from(*value)),
        _ => None,
    })
}

extern "C" fn rt_truthy(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| match heap.value(handle)? {
        Value::Bool { value } => Some(i64::from(*value)),
        _ => None,
    })
}

extern "C" fn rt_copy(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| {
        let value = heap.value(handle)?.clone();
        Some(heap.push(value))
    })
}

extern "C" fn rt_store(frame: *mut Frame, slot: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let value = heap.value(handle)?.clone();
        *heap.value_mut(slot)? = value;
        Some(0)
    })
}

extern "C" fn rt_binary(frame: *mut Frame, op: i64, lhs: i64, rhs: i64) -> i64 {
    run(frame, |heap| {
        let op = *BINARY.get(usize::try_from(op).ok()?)?;
        let value = pure::binary(op, heap.value(lhs)?, heap.value(rhs)?).ok()?;
        Some(heap.push(value))
    })
}

extern "C" fn rt_unary(frame: *mut Frame, op: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let op = if op == 0 { UnOp::Neg } else { UnOp::Not };
        let value = pure::unary(op, heap.value(handle)?.clone()).ok()?;
        Some(heap.push(value))
    })
}

extern "C" fn rt_compound(frame: *mut Frame, op: i64, slot: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let op = *BINARY.get(usize::try_from(op).ok()?)?;
        let value = pure::compound(op, heap.value(slot)?, heap.value(handle)?).ok()?;
        *heap.value_mut(slot)? = value;
        Some(0)
    })
}

extern "C" fn rt_arg(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| {
        let value = heap.value(handle)?.clone();
        heap.args.push(value);
        Some(0)
    })
}

extern "C" fn rt_list(frame: *mut Frame, count: i64) -> i64 {
    run(frame, |heap| {
        let items = heap.take_args(count)?;
        Some(heap.push(Value::list(items)))
    })
}

extern "C" fn rt_wrap(frame: *mut Frame, kind: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let inner = heap.value(handle)?.clone();
        let value = match kind {
            0 => Value::some(inner),
            1 => Value::ok(inner),
            _ => Value::err(inner),
        };
        Some(heap.push(value))
    })
}

extern "C" fn rt_variant(frame: *mut Frame, index: i64, count: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let (owner, name) = tables.variants.get(usize::try_from(index).ok()?)?;
        let payload = heap.take_args(count)?;
        Some(heap.push(Value::variant(owner, name, payload)))
    })
}

/// A record literal, built as the interpreter builds one: every declared field given
/// once, stored in the order the struct declares them.
extern "C" fn rt_record(frame: *mut Frame, index: i64, count: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let shape = tables.records.get(usize::try_from(index).ok()?)?;
        let mut given: Vec<(&str, Value)> = shape
            .given
            .iter()
            .map(String::as_str)
            .zip(heap.take_args(count)?)
            .collect();
        if given.len() != shape.declared.len() {
            return None;
        }
        let mut fields = Vec::with_capacity(shape.declared.len());
        for field in &shape.declared {
            let at = given.iter().position(|(f, _)| f == field)?;
            let (_, value) = given.swap_remove(at);
            fields.push((Arc::from(field.as_str()), value));
        }
        Some(heap.push(Value::Record {
            name: Arc::from(shape.name.as_str()),
            fields: Arc::new(fields),
        }))
    })
}

extern "C" fn rt_field(frame: *mut Frame, handle: i64, name: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let name = tables.names.get(usize::try_from(name).ok()?)?;
        let Value::Record { fields, .. } = heap.value(handle)? else {
            return None;
        };
        let value = fields.iter().find(|(f, _)| **f == **name)?.1.clone();
        Some(heap.push(value))
    })
}

extern "C" fn rt_set_field(frame: *mut Frame, slot: i64, name: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let name = tables.names.get(usize::try_from(name).ok()?)?;
        let value = heap.value(handle)?.clone();
        let Value::Record { fields, .. } = heap.value_mut(slot)? else {
            return None;
        };
        let field = Arc::make_mut(fields)
            .iter_mut()
            .find(|(f, _)| **f == **name)?;
        field.1 = value;
        Some(0)
    })
}

/// Whether compiled code answers a method call itself: only where the interpreter would
/// reach the same pure operation with the same arguments — a method of the receiver's
/// kind, given as many arguments as it takes, mutating exactly when it is written in
/// place, and taking no function. A method of a capability, a principal, or an actor is
/// never answered here: its operations are the interpreter's alone — the broker's, a
/// derivation's, or the scheduler's. Every other call is handed back, and the
/// interpreter does what it does with it: performs it, or reports what is wrong, with
/// its repair.
fn answers(receiver: &Value, name: &str, args: usize, in_place: bool) -> bool {
    if matches!(
        receiver,
        Value::Capability { .. } | Value::Principal { .. } | Value::Actor { .. }
    ) {
        return false;
    }
    pure::method(receiver, name).is_some_and(|method| {
        method.arity.contains(&args) && method.mutating == in_place && !pure::is_higher_order(name)
    })
}

extern "C" fn rt_method(frame: *mut Frame, handle: i64, name: i64, count: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let name = tables.names.get(usize::try_from(name).ok()?)?;
        let args = heap.take_args(count)?;
        let receiver = heap.value(handle)?;
        if !answers(receiver, name, args.len(), false) {
            return None;
        }
        let value = pure::call_pure(receiver, name, &args)?.ok()?;
        Some(heap.push(value))
    })
}

extern "C" fn rt_method_mut(frame: *mut Frame, slot: i64, name: i64, count: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let name = tables.names.get(usize::try_from(name).ok()?)?;
        let args = heap.take_args(count)?;
        let receiver = heap.value_mut(slot)?;
        if !answers(receiver, name, args.len(), true) {
            return None;
        }
        let value = pure::call_mutating(receiver, name, &args)?.ok()?;
        Some(heap.push(value))
    })
}

extern "C" fn rt_function(frame: *mut Frame, path: i64, count: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let path = tables.names.get(usize::try_from(path).ok()?)?;
        let args = heap.take_args(count)?;
        let value = pure::call_function(path, &args)?.ok()?;
        Some(heap.push(value))
    })
}

extern "C" fn rt_iter(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| {
        let items = pure::iteration_items(heap.value(handle)?)?;
        Some(heap.push(Value::List { items }))
    })
}

extern "C" fn rt_len(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| match heap.value(handle)? {
        Value::List { items } => i64::try_from(items.len()).ok(),
        _ => None,
    })
}

extern "C" fn rt_index(frame: *mut Frame, handle: i64, index: i64) -> i64 {
    run(frame, |heap| {
        let Value::List { items } = heap.value(handle)? else {
            return None;
        };
        let item = items.get(usize::try_from(index).ok()?)?.clone();
        Some(heap.push(item))
    })
}

/// `?`: 0 when the value is `Ok` or `Some` with what is inside, 1 when it is `Err` or
/// `None` and leaves the function as it is.
extern "C" fn rt_try(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| match heap.value(handle)? {
        Value::Variant {
            owner,
            name,
            payload,
        } => match (&**owner, &**name) {
            (value::RESULT, "Ok") | (value::OPTION, "Some") if payload.len() == 1 => Some(0),
            (value::RESULT, "Err") | (value::OPTION, "None") => Some(1),
            _ => None,
        },
        _ => None,
    })
}

extern "C" fn rt_unwrap(frame: *mut Frame, handle: i64) -> i64 {
    run(frame, |heap| {
        let Value::Variant { payload, .. } = heap.value(handle)? else {
            return None;
        };
        let inner = payload.first()?.clone();
        Some(heap.push(inner))
    })
}

extern "C" fn rt_match(frame: *mut Frame, pattern: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let tables = Arc::clone(&heap.tables);
        let pattern = tables.patterns.get(usize::try_from(pattern).ok()?)?;
        let mut bound = Vec::new();
        let hit = pure::matches(pattern, heap.value(handle)?, &mut bound);
        heap.bound = bound.into_iter().map(|(_, value)| value).collect();
        Some(i64::from(hit))
    })
}

extern "C" fn rt_bound(frame: *mut Frame, index: i64) -> i64 {
    run(frame, |heap| {
        let value = heap.bound.get(usize::try_from(index).ok()?)?.clone();
        Some(heap.push(value))
    })
}

extern "C" fn rt_mark(frame: *mut Frame) -> i64 {
    run(frame, |heap| Some(index_of(heap.values.len())))
}

/// A function in the general mode begins: it is on the call chain, and the heap is
/// marked where it stood.
extern "C" fn rt_enter(frame: *mut Frame, function: i64) -> i64 {
    run(frame, |heap| {
        heap.calls.push(usize::try_from(function).ok()?);
        Some(index_of(heap.values.len()))
    })
}

extern "C" fn rt_truncate(frame: *mut Frame, mark: i64) -> i64 {
    run(frame, |heap| {
        heap.values.truncate(usize::try_from(mark).ok()?);
        Some(0)
    })
}

/// A function's result, kept at its mark and everything above that given back.
extern "C" fn rt_return(frame: *mut Frame, mark: i64, handle: i64) -> i64 {
    run(frame, |heap| {
        let mark = usize::try_from(mark).ok()?;
        let at = usize::try_from(handle).ok()?;
        let value = if at >= mark {
            std::mem::replace(heap.values.get_mut(at)?, Value::Unit)
        } else {
            heap.values.get(at)?.clone()
        };
        heap.values.truncate(mark);
        heap.calls.pop();
        Some(heap.push(value))
    })
}

/// An expression compiled code does not evaluate itself, asked of the run (M20.6). The
/// values of the locals in scope were gathered as its arguments; the run is told, too,
/// the compiled functions on the way to it, the ones that ran since compiled code last
/// asked, how deep it is, and the steps it spent. What the run answers comes back as a
/// handle; a run that left the expression, or that is not there to ask, stops the call.
extern "C" fn rt_back(frame: *mut Frame, site: i64, count: i64) -> i64 {
    let Some((frame, heap, ran)) = parts(frame) else {
        return 0;
    };
    let tables = Arc::clone(&heap.tables);
    let asked = usize::try_from(site)
        .ok()
        .and_then(|at| tables.sites.get(at));
    let (Some(asked), Some(values)) = (asked, heap.take_args(count)) else {
        if frame.failure == 0 {
            frame.failure = INTERPRET;
        }
        return 0;
    };
    let since = tables
        .functions
        .iter()
        .enumerate()
        .filter(|(bit, _)| {
            ran.get(bit / 64)
                .is_some_and(|word| word & (1 << (bit % 64)) != 0)
        })
        .map(|(_, name)| name.as_str())
        .collect();
    ran.fill(0);
    let left = u64::try_from(frame.steps.max(0)).unwrap_or(0);
    let site = Site {
        at: asked.at,
        scope: asked.names.iter().cloned().zip(values).collect(),
        calls: heap
            .calls
            .iter()
            .filter_map(|&function| tables.functions.get(function).map(String::as_str))
            .collect(),
        ran: since,
        depth: u64::try_from(frame.depth).unwrap_or(0),
        steps: heap.budget.saturating_sub(left),
    };
    match heap.back.interpret(site) {
        Answer::Value(value, steps) => {
            heap.budget = crate::held(steps);
            frame.steps = i64::try_from(heap.budget).unwrap_or(i64::MAX);
            heap.push(value)
        }
        Answer::Left => {
            if frame.failure == 0 {
                frame.failure = LEFT;
            }
            0
        }
        Answer::HandBack => {
            if frame.failure == 0 {
                frame.failure = INTERPRET;
            }
            0
        }
    }
}

/// No arm of a `match` applied: the interpreter reports it.
extern "C" fn rt_no_match(frame: *mut Frame) -> i64 {
    run(frame, |_| None)
}

/// The runtime as the JIT is told of it: each function's name, its address, and how
/// many 64-bit arguments it takes after the frame.
pub(crate) fn runtime() -> Vec<(&'static str, *const u8, usize)> {
    vec![
        ("rt_const", rt_const as *const u8, 1),
        ("rt_int", rt_int as *const u8, 1),
        ("rt_bool", rt_bool as *const u8, 1),
        ("rt_unit", rt_unit as *const u8, 0),
        ("rt_unbox", rt_unbox as *const u8, 2),
        ("rt_truthy", rt_truthy as *const u8, 1),
        ("rt_copy", rt_copy as *const u8, 1),
        ("rt_store", rt_store as *const u8, 2),
        ("rt_binary", rt_binary as *const u8, 3),
        ("rt_unary", rt_unary as *const u8, 2),
        ("rt_compound", rt_compound as *const u8, 3),
        ("rt_arg", rt_arg as *const u8, 1),
        ("rt_list", rt_list as *const u8, 1),
        ("rt_wrap", rt_wrap as *const u8, 2),
        ("rt_variant", rt_variant as *const u8, 2),
        ("rt_record", rt_record as *const u8, 2),
        ("rt_field", rt_field as *const u8, 2),
        ("rt_set_field", rt_set_field as *const u8, 3),
        ("rt_method", rt_method as *const u8, 3),
        ("rt_method_mut", rt_method_mut as *const u8, 3),
        ("rt_function", rt_function as *const u8, 2),
        ("rt_iter", rt_iter as *const u8, 1),
        ("rt_len", rt_len as *const u8, 1),
        ("rt_index", rt_index as *const u8, 2),
        ("rt_try", rt_try as *const u8, 1),
        ("rt_unwrap", rt_unwrap as *const u8, 1),
        ("rt_match", rt_match as *const u8, 2),
        ("rt_bound", rt_bound as *const u8, 1),
        ("rt_mark", rt_mark as *const u8, 0),
        ("rt_enter", rt_enter as *const u8, 1),
        ("rt_truncate", rt_truncate as *const u8, 1),
        ("rt_return", rt_return as *const u8, 2),
        ("rt_back", rt_back as *const u8, 2),
        ("rt_no_match", rt_no_match as *const u8, 0),
    ]
}

// --- What compiles --------------------------------------------------------------------

/// The names a pattern binds, in the order `pure::matches` binds them.
fn bindings(pattern: &Pattern, out: &mut Vec<String>) {
    match pattern {
        Pattern::Ident { ident, .. } if pure_binding(&ident.text) => out.push(ident.text.clone()),
        Pattern::Ctor { args, .. } => {
            for arg in args {
                bindings(arg, out);
            }
        }
        _ => {}
    }
}

fn pure_binding(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
}

/// How a local is held: whether it is a `var`, and whether it is declared authority —
/// a capability or a principal — whose operations are the run's alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) mutable: bool,
    pub(crate) authority: bool,
}

/// Whether a parameter is declared authority: a capability, the prelude's or one the
/// module declares, or a principal.
pub(crate) fn authority(param: &Param, program: &Program) -> bool {
    let Some(mut ty) = param.ty.as_ref() else {
        return false;
    };
    while let Type::Ref { inner, .. } = ty {
        ty = inner;
    }
    let Type::Named { path, .. } = ty else {
        return false;
    };
    let name = path.dotted();
    name == "Principal"
        || program.capabilities.contains(name.as_str())
        || prelude::capability(&name).is_some()
}

/// Whether compiled code asks the run to evaluate a call rather than making it itself
/// (M20.6): an effect; an operation of authority, or one no value has; a method that
/// takes a function; a call of a function value, of a module function that is not
/// compiled, or with named arguments. The interpreter evaluates each as it would there.
pub(crate) fn asked(
    callee: &Expr,
    args: &[Arg],
    held: &dyn Fn(&str) -> Option<Held>,
    compiled: &dyn Fn(&str) -> bool,
    program: &Program,
) -> bool {
    if args.iter().any(|arg| arg.name.is_some()) {
        return true;
    }
    match callee {
        Expr::Name { ident, .. } => {
            let name = ident.text.as_str();
            held(name).is_some() || (program.functions.contains(name) && !compiled(name))
        }
        Expr::Field { base, field, .. } => {
            if let Expr::Name { ident, .. } = base.as_ref() {
                match held(&ident.text) {
                    // An enum's variant, or a prelude function, compiled code makes;
                    // anything else on a bare name — an effect, chiefly — the run does.
                    None => {
                        let path = format!("{}.{}", ident.text, field.text);
                        return !program.enums.contains_key(ident.text.as_str())
                            && prelude::function(&path).is_none();
                    }
                    Some(held) if held.authority => return true,
                    Some(_) => {}
                }
            }
            let method = field.text.as_str();
            pure::is_higher_order(method) || !prelude::METHODS.iter().any(|m| m.name == method)
        }
        _ => true,
    }
}

/// Whether the run can evaluate `expr` for compiled code, in a scope of the locals there:
/// nothing in it writes a local or leaves the expression — no assignment, no mutating
/// method on a name, no `return`, `?`, `break`, or `continue` — outside the function
/// literals in it, whose bodies are their own (M20.6).
fn interpretable(expr: &Expr) -> Result<(), String> {
    match expr {
        Expr::Closure { .. } => Ok(()),
        Expr::Return { .. } => Err(leaves("`return`")),
        Expr::Try { .. } => Err(leaves("`?`")),
        Expr::Break { .. } | Expr::Continue { .. } => Err(leaves("`break` or `continue`")),
        Expr::Call { callee, args, .. } => {
            if let Expr::Field { base, field, .. } = callee.as_ref() {
                if prelude::is_mutating_method(&field.text)
                    && matches!(base.as_ref(), Expr::Name { .. })
                {
                    return Err(leaves(&format!("`.{}`", field.text)));
                }
            }
            interpretable(callee)?;
            args.iter().try_for_each(|arg| interpretable(&arg.value))
        }
        Expr::If {
            cond,
            then_block,
            else_branch,
            ..
        } => {
            interpretable(cond)?;
            interpretable_block(then_block)?;
            if let Some(branch) = else_branch {
                interpretable(branch)?;
            }
            Ok(())
        }
        Expr::Block { block, .. } => interpretable_block(block),
        Expr::While { cond, body, .. } => {
            interpretable(cond)?;
            interpretable_block(body)
        }
        Expr::For { iter, body, .. } => {
            interpretable(iter)?;
            interpretable_block(body)
        }
        Expr::As {
            principal, body, ..
        } => {
            interpretable(principal)?;
            interpretable_block(body)
        }
        other => {
            let mut found = Ok(());
            other.for_each_child(&mut |child| {
                if found.is_ok() {
                    found = interpretable(child);
                }
            });
            found
        }
    }
}

fn interpretable_block(block: &Block) -> Result<(), String> {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Assign { .. } => return Err(leaves("an assignment")),
            Stmt::Let { value, .. } => interpretable(value)?,
            Stmt::Expr { expr, .. } => interpretable(expr)?,
        }
    }
    if let Some(tail) = &block.tail {
        interpretable(tail)?;
    }
    Ok(())
}

/// Why an expression with `what` in it is not one compiled code can ask the run for.
fn leaves(what: &str) -> String {
    format!("it has {what} in an expression it would ask the run for, which compiled code does not do yet")
}

/// What compiling a body in the general mode found: how many expressions it asks the run
/// for, and the compiled functions it calls itself.
pub(crate) struct Checked {
    pub(crate) asks: usize,
    pub(crate) calls: HashSet<String>,
}

/// Whether a body compiles in the general mode, given the functions that compile.
pub(crate) fn check(
    sig: &FnSig,
    body: &Block,
    program: &Program,
    compiled: &HashSet<&str>,
) -> Result<Checked, String> {
    let params = sig
        .params
        .iter()
        .map(|p| {
            let held = Held {
                mutable: p.mutable,
                authority: authority(p, program),
            };
            (p.name.text.clone(), held)
        })
        .collect();
    let mut check = Check {
        program,
        compiled,
        scopes: vec![params],
        loops: 0,
        asks: 0,
        calls: HashSet::new(),
    };
    check.block(body)?;
    Ok(Checked {
        asks: check.asks,
        calls: check.calls,
    })
}

struct Check<'p> {
    program: &'p Program<'p>,
    compiled: &'p HashSet<&'p str>,
    scopes: Vec<HashMap<String, Held>>,
    loops: usize,
    asks: usize,
    calls: HashSet<String>,
}

impl Check<'_> {
    fn local(&self, name: &str) -> Option<Held> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn bind(&mut self, name: &str, mutable: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            let held = Held {
                mutable,
                authority: false,
            };
            scope.insert(name.to_string(), held);
        }
    }

    fn block(&mut self, block: &Block) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        for stmt in &block.stmts {
            self.stmt(stmt)?;
        }
        if let Some(tail) = &block.tail {
            self.expr(tail)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                value,
                ..
            } => {
                self.expr(value)?;
                self.bind(&name.text, *mutable);
                Ok(())
            }
            Stmt::Assign { target, value, .. } => {
                let base = match target {
                    Expr::Name { ident, .. } => ident,
                    Expr::Field { base, .. } => match base.as_ref() {
                        Expr::Name { ident, .. } => ident,
                        _ => return Err("it assigns to a field of a field".to_string()),
                    },
                    _ => return Err("it assigns to what is not a variable".to_string()),
                };
                if !self.local(&base.text).is_some_and(|held| held.mutable) {
                    return Err(format!("`{}` is not a `var`", base.text));
                }
                self.expr(value)
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
        }
    }

    /// Whether `name` is a declared enum here, not hidden by a local.
    fn enum_named<'e>(&self, expr: &'e Expr) -> Option<&'e str> {
        let Expr::Name { ident, .. } = expr else {
            return None;
        };
        if self.local(&ident.text).is_some() {
            return None;
        }
        self.program
            .enums
            .contains_key(ident.text.as_str())
            .then_some(ident.text.as_str())
    }

    fn args(&mut self, args: &[Arg]) -> Result<(), String> {
        args.iter().try_for_each(|arg| self.expr(&arg.value))
    }

    /// Whether compiled code asks the run for this call.
    fn asks(&self, callee: &Expr, args: &[Arg]) -> bool {
        asked(
            callee,
            args,
            &|name| self.local(name),
            &|name| self.compiled.contains(name),
            self.program,
        )
    }

    /// An expression compiled code asks the run for: one the run can evaluate there.
    fn ask(&mut self, expr: &Expr) -> Result<(), String> {
        interpretable(expr)?;
        self.asks += 1;
        Ok(())
    }

    fn expr(&mut self, expr: &Expr) -> Result<(), String> {
        match expr {
            Expr::Lit { value, .. } => pure::literal(value)
                .map(|_| ())
                .map_err(|_| "a literal it holds is not a value".to_string()),
            Expr::Name { ident, .. } => {
                let name = ident.text.as_str();
                if self.local(name).is_some()
                    || name == "None"
                    || self.program.functions.contains(name)
                {
                    Ok(())
                } else {
                    Err(format!(
                        "it uses `{name}` as a value, which is not compiled yet"
                    ))
                }
            }
            Expr::Field { base, field, .. } => self.field(base, field),
            Expr::Call { callee, args, .. } => {
                if self.asks(callee, args) {
                    return self.ask(expr);
                }
                self.call(callee, args)
            }
            Expr::Closure { .. } => self.ask(expr),
            Expr::Unary { op, expr, .. } => match op {
                UnOp::Neg | UnOp::Not => self.expr(expr),
                _ => Err("it takes a reference, which is not compiled yet".to_string()),
            },
            Expr::Binary { lhs, rhs, .. } => {
                self.expr(lhs)?;
                self.expr(rhs)
            }
            Expr::Try { expr, .. } => self.expr(expr),
            Expr::List { elems, .. } => elems.iter().try_for_each(|e| self.expr(e)),
            Expr::Record { name, fields, .. } => {
                if !self.program.structs.contains_key(name.text.as_str()) {
                    return Err(format!(
                        "`{}` is not a struct this module declares",
                        name.text
                    ));
                }
                fields.iter().try_for_each(|f| self.expr(&f.value))
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.arms(scrutinee, arms),
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                self.expr(cond)?;
                self.block(then_block)?;
                else_branch.as_ref().map_or(Ok(()), |e| self.expr(e))
            }
            Expr::Block { block, .. } => self.block(block),
            Expr::While { cond, body, .. } => {
                self.expr(cond)?;
                self.loops += 1;
                let inside = self.block(body);
                self.loops -= 1;
                inside
            }
            Expr::For {
                var,
                mutable,
                iter,
                body,
                ..
            } => {
                self.expr(iter)?;
                self.loops += 1;
                let held = Held {
                    mutable: *mutable,
                    authority: false,
                };
                self.scopes.push(HashMap::from([(var.text.clone(), held)]));
                let inside = self.block(body);
                self.scopes.pop();
                self.loops -= 1;
                inside
            }
            Expr::Return { value, .. } => value.as_ref().map_or(Ok(()), |v| self.expr(v)),
            Expr::Break { .. } | Expr::Continue { .. } if self.loops > 0 => Ok(()),
            other => Err(format!(
                "it uses {}, which is not compiled yet",
                crate::construct(other)
            )),
        }
    }

    /// A field of a value, or a variant of one of the module's enums with no payload.
    fn field(&mut self, base: &Expr, field: &Ident) -> Result<(), String> {
        let Some(owner) = self.enum_named(base) else {
            return self.expr(base);
        };
        let found = self.program.enums[owner]
            .iter()
            .any(|(v, arity)| *v == field.text && *arity == 0);
        if found {
            Ok(())
        } else {
            Err(format!(
                "`{owner}.{}` is not a variant without a payload",
                field.text
            ))
        }
    }

    /// A `match`: its scrutinee, and each arm's body with what its pattern binds in scope.
    fn arms(&mut self, scrutinee: &Expr, arms: &[Arm]) -> Result<(), String> {
        self.expr(scrutinee)?;
        for arm in arms {
            let mut names = Vec::new();
            bindings(&arm.pattern, &mut names);
            let bound = Held {
                mutable: false,
                authority: false,
            };
            self.scopes
                .push(names.into_iter().map(|n| (n, bound)).collect());
            let body = self.expr(&arm.body);
            self.scopes.pop();
            body?;
        }
        Ok(())
    }

    /// A call compiled code makes itself: of a compiled function, a prelude function, a
    /// variant, or a method of a value.
    fn call(&mut self, callee: &Expr, args: &[Arg]) -> Result<(), String> {
        match callee {
            Expr::Name { ident, .. } => {
                let name = ident.text.as_str();
                if self.program.functions.contains(name) {
                    self.calls.insert(name.to_string());
                } else if matches!(name, "Some" | "Ok" | "Err") {
                    if args.len() != 1 {
                        return Err(format!("its `{name}` is not given one value"));
                    }
                } else if prelude::function(name).is_none() {
                    return Err(format!("it calls `{name}`, which is not compiled"));
                }
                self.args(args)
            }
            Expr::Field { base, field, .. } => {
                if let Some(owner) = self.enum_named(base) {
                    let found = self.program.enums[owner]
                        .iter()
                        .any(|(v, arity)| *v == field.text && *arity == args.len());
                    if !found {
                        return Err(format!("`{owner}.{}` is not given its payload", field.text));
                    }
                    return self.args(args);
                }
                if let Expr::Name { ident, .. } = base.as_ref() {
                    if self.local(&ident.text).is_none() {
                        // A prelude function: everything else on a bare name is asked for.
                        return self.args(args);
                    }
                }
                if prelude::is_mutating_method(&field.text) {
                    let owned = matches!(
                        base.as_ref(),
                        Expr::Name { ident, .. } if self.local(&ident.text).is_some_and(|held| held.mutable)
                    );
                    if !owned {
                        return Err(format!("it calls `.{}` on what is not a `var`", field.text));
                    }
                } else {
                    self.expr(base)?;
                }
                self.args(args)
            }
            _ => Err("it calls what is not a name".to_string()),
        }
    }
}

// --- Lowering -------------------------------------------------------------------------

impl Lower<'_, '_> {
    /// The runtime function `name`, as this function refers to it.
    fn runtime_ref(&mut self, name: &'static str) -> FuncRef {
        if let Some(found) = self.rt_refs.get(name) {
            return *found;
        }
        let id = self.rt_ids[name];
        let found = self.jit.declare_func_in_func(id, self.b.func);
        self.rt_refs.insert(name, found);
        found
    }

    /// Call the runtime: the frame, then `args`; what it gives back.
    fn rt(&mut self, name: &'static str, args: &[IrValue]) -> IrValue {
        let reference = self.runtime_ref(name);
        let mut given = vec![self.frame()];
        given.extend_from_slice(args);
        let call = self.b.ins().call(reference, &given);
        self.b.inst_results(call)[0]
    }

    /// Call the runtime, and go back to the caller if the operation failed.
    fn rt_checked(&mut self, name: &'static str, args: &[IrValue]) -> IrValue {
        let value = self.rt(name, args);
        self.back_if_failed();
        value
    }

    fn number(&mut self, n: i64) -> IrValue {
        self.b.ins().iconst(types::I64, n)
    }

    fn table(&mut self) -> &mut Tables {
        self.tables
    }

    /// A function in the general mode: its values are handles.
    pub(crate) fn general_function(&mut self, sig: &FnSig, body: &Block, bit: usize) {
        let given = self.enter(bit);
        let function = self.number(index_of(bit));
        let mark = self.rt("rt_enter", &[function]);
        self.mark = Some(mark);
        let mut scope = HashMap::new();
        for (param, value) in sig.params.iter().zip(&given[1..]) {
            let held = if param.mutable {
                self.rt("rt_copy", &[*value])
            } else {
                *value
            };
            let var = self.b.declare_var(types::I64);
            self.b.def_var(var, held);
            scope.insert(
                param.name.text.clone(),
                Local {
                    var,
                    mutable: param.mutable,
                    authority: authority(param, self.program),
                },
            );
        }
        self.scopes.push(scope);
        let value = self.gblock(body);
        self.give_back(value);
        self.scopes.pop();
    }

    /// Return a handle, keeping only it of what this function allocated.
    fn give_back(&mut self, handle: IrValue) {
        let mark = self.mark.expect("a general function marks the heap");
        let kept = self.rt("rt_return", &[mark, handle]);
        self.b.ins().return_(&[kept]);
    }

    fn local_of(&self, name: &str) -> Option<Local> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn bind(&mut self, name: &str, handle: IrValue, mutable: bool) {
        let var = self.b.declare_var(types::I64);
        self.b.def_var(var, handle);
        if let Some(scope) = self.scopes.last_mut() {
            let local = Local {
                var,
                mutable,
                authority: false,
            };
            scope.insert(name.to_string(), local);
        }
    }

    /// Whether compiled code asks the run for this call.
    fn asks(&self, callee: &Expr, args: &[Arg]) -> bool {
        let held = |name: &str| {
            self.local_of(name).map(|local| Held {
                mutable: local.mutable,
                authority: local.authority,
            })
        };
        let compiled = |name: &str| self.modes.contains_key(name);
        asked(callee, args, &held, &compiled, self.program)
    }

    /// Ask the run to evaluate the expression at `at`, where compiled code is (M20.6):
    /// every local in scope is given, the innermost of each name.
    fn ask(&mut self, at: Span) -> IrValue {
        let mut visible: BTreeMap<String, Local> = BTreeMap::new();
        for scope in &self.scopes {
            for (name, local) in scope {
                visible.insert(name.clone(), *local);
            }
        }
        for local in visible.values() {
            let handle = self.b.use_var(local.var);
            self.rt_checked("rt_arg", &[handle]);
        }
        let count = self.number(index_of(visible.len()));
        let site = self.table().site(at, visible.into_keys().collect());
        let site = self.number(site);
        self.rt_checked("rt_back", &[site, count])
    }

    fn gblock(&mut self, block: &Block) -> IrValue {
        self.scopes.push(HashMap::new());
        for stmt in &block.stmts {
            self.gstmt(stmt);
        }
        let value = match &block.tail {
            Some(tail) => self.gexpr(tail),
            None => self.rt("rt_unit", &[]),
        };
        self.scopes.pop();
        value
    }

    fn gstmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                value,
                ..
            } => {
                let handle = self.gexpr(value);
                // A `var` owns its slot; a `let` of a `var` takes what it holds now.
                let reads_var = matches!(
                    value,
                    Expr::Name { ident, .. } if self.local_of(&ident.text).is_some_and(|l| l.mutable)
                );
                let held = if *mutable || reads_var {
                    self.rt("rt_copy", &[handle])
                } else {
                    handle
                };
                self.bind(&name.text, held, *mutable);
            }
            Stmt::Assign {
                target, op, value, ..
            } => self.assign(target, *op, value),
            Stmt::Expr { expr, .. } => {
                self.gexpr(expr);
            }
        }
    }

    fn assign(&mut self, target: &Expr, op: AssignOp, value: &Expr) {
        let operator = |op: AssignOp| match op {
            AssignOp::Add => BinOp::Add,
            _ => BinOp::Sub,
        };
        match target {
            Expr::Name { ident, .. } => {
                let slot = self
                    .b
                    .use_var(self.local_of(&ident.text).expect("a var").var);
                let given = self.gexpr(value);
                if op == AssignOp::Set {
                    self.rt_checked("rt_store", &[slot, given]);
                } else {
                    let op = self.number(binary_number(operator(op)));
                    self.rt_checked("rt_compound", &[op, slot, given]);
                }
            }
            Expr::Field { base, field, .. } => {
                let Expr::Name { ident, .. } = base.as_ref() else {
                    unreachable!("the check admitted only a field of a var");
                };
                let slot = self
                    .b
                    .use_var(self.local_of(&ident.text).expect("a var").var);
                let name = self.table().name(&field.text);
                let name = self.number(name);
                let given = self.gexpr(value);
                let new = if op == AssignOp::Set {
                    given
                } else {
                    let current = self.rt_checked("rt_field", &[slot, name]);
                    let current = self.rt("rt_copy", &[current]);
                    let op = self.number(binary_number(operator(op)));
                    self.rt_checked("rt_compound", &[op, current, given]);
                    current
                };
                self.rt_checked("rt_set_field", &[slot, name, new]);
            }
            _ => unreachable!("the check admitted only variables and their fields"),
        }
    }

    fn constant(&mut self, value: Value) -> IrValue {
        let index = self.table().constant(value);
        let index = self.number(index);
        self.rt("rt_const", &[index])
    }

    /// Gather arguments for the next operation, in order.
    fn gather(&mut self, args: &[Arg]) -> IrValue {
        for arg in args {
            let handle = self.gexpr(&arg.value);
            self.rt_checked("rt_arg", &[handle]);
        }
        self.number(index_of(args.len()))
    }

    fn enum_named<'e>(&self, expr: &'e Expr) -> Option<&'e str> {
        let Expr::Name { ident, .. } = expr else {
            return None;
        };
        (self.local_of(&ident.text).is_none()
            && self.program.enums.contains_key(ident.text.as_str()))
        .then_some(ident.text.as_str())
    }

    #[allow(clippy::too_many_lines)]
    fn gexpr(&mut self, expr: &Expr) -> IrValue {
        match expr {
            Expr::Lit { value, .. } => {
                let value = pure::literal(value).expect("the check admitted it");
                self.constant(value)
            }
            Expr::Name { ident, .. } => match self.local_of(&ident.text) {
                Some(local) => self.b.use_var(local.var),
                None if ident.text == "None" => self.constant(Value::none()),
                // A function of the module, named bare, is a function value.
                None => self.constant(Value::Fn {
                    name: ident.text.clone(),
                }),
            },
            Expr::Field { base, field, .. } => {
                if let Some(owner) = self.enum_named(base) {
                    return self.constant(Value::variant(owner, &field.text, Vec::new()));
                }
                let handle = self.gexpr(base);
                let name = self.table().name(&field.text);
                let name = self.number(name);
                self.rt_checked("rt_field", &[handle, name])
            }
            Expr::Call { callee, args, span } => {
                if self.asks(callee, args) {
                    return self.ask(*span);
                }
                self.gcall(callee, args, *span)
            }
            Expr::Closure { span, .. } => self.ask(*span),
            Expr::Unary { op, expr, .. } => {
                let handle = self.gexpr(expr);
                let op = self.number(i64::from(*op != UnOp::Neg));
                self.rt_checked("rt_unary", &[op, handle])
            }
            Expr::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
                ..
            } => {
                let left = self.gexpr(lhs);
                let left = self.rt_checked("rt_truthy", &[left]);
                let right = self.b.create_block();
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                let decided = [BlockArg::Value(left)];
                if *op == BinOp::And {
                    self.b.ins().brif(left, right, &[], done, &decided);
                } else {
                    self.b.ins().brif(left, done, &decided, right, &[]);
                }
                self.b.seal_block(right);
                self.b.switch_to_block(right);
                let value = self.gexpr(rhs);
                let value = self.rt_checked("rt_truthy", &[value]);
                self.b.ins().jump(done, &[BlockArg::Value(value)]);
                self.b.seal_block(done);
                self.b.switch_to_block(done);
                let flag = self.b.block_params(done)[0];
                self.rt("rt_bool", &[flag])
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (l, r) = (self.gexpr(lhs), self.gexpr(rhs));
                let op = self.number(binary_number(*op));
                self.rt_checked("rt_binary", &[op, l, r])
            }
            Expr::Try { expr, .. } => {
                let handle = self.gexpr(expr);
                let leaves = self.rt_checked("rt_try", &[handle]);
                let back = self.b.create_block();
                let go_on = self.b.create_block();
                self.b.ins().brif(leaves, back, &[], go_on, &[]);
                self.b.seal_block(back);
                self.b.seal_block(go_on);
                self.b.switch_to_block(back);
                self.give_back(handle);
                self.b.switch_to_block(go_on);
                self.rt_checked("rt_unwrap", &[handle])
            }
            Expr::List { elems, .. } => {
                for elem in elems {
                    let handle = self.gexpr(elem);
                    self.rt_checked("rt_arg", &[handle]);
                }
                let count = self.number(index_of(elems.len()));
                self.rt_checked("rt_list", &[count])
            }
            Expr::Record { name, fields, .. } => {
                for init in fields {
                    let handle = self.gexpr(&init.value);
                    self.rt_checked("rt_arg", &[handle]);
                }
                let declared = self.program.structs[name.text.as_str()]
                    .iter()
                    .map(|f| (*f).to_string())
                    .collect();
                let shape = RecordShape {
                    name: name.text.clone(),
                    declared,
                    given: fields.iter().map(|f| f.name.text.clone()).collect(),
                };
                let index = self.table().record(shape);
                let index = self.number(index);
                let count = self.number(index_of(fields.len()));
                self.rt_checked("rt_record", &[index, count])
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let handle = self.gexpr(scrutinee);
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                for arm in arms {
                    let pattern = self.table().pattern(&arm.pattern);
                    let pattern = self.number(pattern);
                    let hit = self.rt_checked("rt_match", &[pattern, handle]);
                    let this = self.b.create_block();
                    let next = self.b.create_block();
                    self.b.ins().brif(hit, this, &[], next, &[]);
                    self.b.seal_block(this);
                    self.b.seal_block(next);
                    self.b.switch_to_block(this);
                    let mut names = Vec::new();
                    bindings(&arm.pattern, &mut names);
                    self.scopes.push(HashMap::new());
                    for (k, name) in names.iter().enumerate() {
                        let k = self.number(index_of(k));
                        let bound = self.rt("rt_bound", &[k]);
                        self.bind(name, bound, false);
                    }
                    let value = self.gexpr(&arm.body);
                    self.scopes.pop();
                    self.b.ins().jump(done, &[BlockArg::Value(value)]);
                    self.b.switch_to_block(next);
                }
                self.rt_checked("rt_no_match", &[]);
                let nothing = self.rt("rt_unit", &[]);
                self.b.ins().jump(done, &[BlockArg::Value(nothing)]);
                self.b.seal_block(done);
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                let question = self.gexpr(cond);
                let question = self.rt_checked("rt_truthy", &[question]);
                let then = self.b.create_block();
                let other = self.b.create_block();
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                self.b.ins().brif(question, then, &[], other, &[]);
                self.b.seal_block(then);
                self.b.seal_block(other);
                self.b.switch_to_block(then);
                let value = self.gblock(then_block);
                self.b.ins().jump(done, &[BlockArg::Value(value)]);
                self.b.switch_to_block(other);
                let value = match else_branch {
                    Some(branch) => self.gexpr(branch),
                    None => self.rt("rt_unit", &[]),
                };
                self.b.ins().jump(done, &[BlockArg::Value(value)]);
                self.b.seal_block(done);
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Expr::Block { block, .. } => self.gblock(block),
            Expr::While { cond, body, span } => {
                let mark = self.rt("rt_mark", &[]);
                let head = self.b.create_block();
                let inside = self.b.create_block();
                let exit = self.b.create_block();
                self.b.ins().jump(head, &[]);
                self.b.switch_to_block(head);
                self.rt("rt_truncate", &[mark]);
                self.step(*span);
                let question = self.gexpr(cond);
                let question = self.rt_checked("rt_truthy", &[question]);
                self.b.ins().brif(question, inside, &[], exit, &[]);
                self.b.seal_block(inside);
                self.b.switch_to_block(inside);
                self.loops.push((head, exit));
                self.gblock(body);
                self.loops.pop();
                self.b.ins().jump(head, &[]);
                self.b.seal_block(head);
                self.b.seal_block(exit);
                self.b.switch_to_block(exit);
                self.rt("rt_truncate", &[mark]);
                self.rt("rt_unit", &[])
            }
            Expr::For {
                var,
                mutable,
                iter,
                body,
                span,
            } => {
                let walked = self.gexpr(iter);
                let items = self.rt_checked("rt_iter", &[walked]);
                let count = self.rt("rt_len", &[items]);
                let mark = self.rt("rt_mark", &[]);
                let at = self.b.declare_var(types::I64);
                let zero = self.number(0);
                self.b.def_var(at, zero);
                let head = self.b.create_block();
                let inside = self.b.create_block();
                let exit = self.b.create_block();
                self.b.ins().jump(head, &[]);
                self.b.switch_to_block(head);
                self.rt("rt_truncate", &[mark]);
                self.step(*span);
                let index = self.b.use_var(at);
                let finished = self
                    .b
                    .ins()
                    .icmp(IntCC::SignedGreaterThanOrEqual, index, count);
                self.b.ins().brif(finished, exit, &[], inside, &[]);
                self.b.seal_block(inside);
                self.b.switch_to_block(inside);
                let item = self.rt("rt_index", &[items, index]);
                let next = self.b.ins().iadd_imm_s(index, 1);
                self.b.def_var(at, next);
                self.scopes.push(HashMap::new());
                self.bind(&var.text, item, *mutable);
                self.loops.push((head, exit));
                self.gblock(body);
                self.loops.pop();
                self.scopes.pop();
                self.b.ins().jump(head, &[]);
                self.b.seal_block(head);
                self.b.seal_block(exit);
                self.b.switch_to_block(exit);
                self.rt("rt_truncate", &[mark]);
                self.rt("rt_unit", &[])
            }
            Expr::Return { value, .. } => {
                let handle = match value {
                    Some(value) => self.gexpr(value),
                    None => self.rt("rt_unit", &[]),
                };
                self.give_back(handle);
                self.unreachable()
            }
            Expr::Break { .. } => {
                let (_, exit) = *self.loops.last().expect("the check admitted it in a loop");
                self.b.ins().jump(exit, &[]);
                self.unreachable()
            }
            Expr::Continue { .. } => {
                let (head, _) = *self.loops.last().expect("the check admitted it in a loop");
                self.b.ins().jump(head, &[]);
                self.unreachable()
            }
            _ => unreachable!("the check admitted nothing else"),
        }
    }

    fn gcall(&mut self, callee: &Expr, args: &[Arg], span: Span) -> IrValue {
        match callee {
            Expr::Name { ident, .. } => {
                let name = ident.text.as_str();
                if self.program.functions.contains(name) {
                    return self.call_function(name, args, span);
                }
                if let Some(kind) = ["Some", "Ok", "Err"].iter().position(|k| *k == name) {
                    let handle = self.gexpr(&args[0].value);
                    let kind = self.number(index_of(kind));
                    return self.rt_checked("rt_wrap", &[kind, handle]);
                }
                let count = self.gather(args);
                let path = self.table().name(name);
                let path = self.number(path);
                self.rt_checked("rt_function", &[path, count])
            }
            Expr::Field { base, field, .. } => {
                if let Some(owner) = self.enum_named(base) {
                    let owner = owner.to_string();
                    let count = self.gather(args);
                    let index = self.table().variant(&owner, &field.text);
                    let index = self.number(index);
                    return self.rt_checked("rt_variant", &[index, count]);
                }
                if let Expr::Name { ident, .. } = base.as_ref() {
                    if self.local_of(&ident.text).is_none() {
                        let path = format!("{}.{}", ident.text, field.text);
                        let count = self.gather(args);
                        let path = self.table().name(&path);
                        let path = self.number(path);
                        return self.rt_checked("rt_function", &[path, count]);
                    }
                }
                let name = self.table().name(&field.text);
                let name = self.number(name);
                if prelude::is_mutating_method(&field.text) {
                    let Expr::Name { ident, .. } = base.as_ref() else {
                        unreachable!("the check admitted a mutating method only on a var");
                    };
                    let slot = self
                        .b
                        .use_var(self.local_of(&ident.text).expect("a var").var);
                    let count = self.gather(args);
                    return self.rt_checked("rt_method_mut", &[slot, name, count]);
                }
                let receiver = self.gexpr(base);
                let count = self.gather(args);
                self.rt_checked("rt_method", &[receiver, name, count])
            }
            _ => unreachable!("the check admitted only calls by name"),
        }
    }

    /// A call of another compiled function from the general mode: handles to a general
    /// one; numbers to and from one in the integer core.
    fn call_function(&mut self, name: &str, args: &[Arg], span: Span) -> IrValue {
        let mode = self.modes[name].clone();
        let mut given = Vec::with_capacity(args.len());
        match &mode {
            Mode::General => {
                for arg in args {
                    given.push(self.gexpr(&arg.value));
                }
                self.call_compiled(name, given, span)
            }
            Mode::Core { params, ret } => {
                for (arg, kind) in args.iter().zip(params) {
                    let handle = self.gexpr(&arg.value);
                    let kind = self.number(i64::from(*kind == crate::Ty::Bool));
                    given.push(self.rt_checked("rt_unbox", &[handle, kind]));
                }
                let value = self.call_compiled(name, given, span);
                if *ret == crate::Ty::Bool {
                    self.rt("rt_bool", &[value])
                } else {
                    self.rt("rt_int", &[value])
                }
            }
        }
    }
}

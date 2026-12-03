//! The standard prelude's signatures, as data.
//!
//! Every built-in method and function is one row here: what it applies to, how many
//! arguments it takes, and whether it writes through its receiver. The interpreter
//! implements exactly these rows (a test in `wyrd-eval` fails the build if the two
//! drift apart), and the checker reads them — today to reject a mutating method on an
//! immutable binding, later to type-check calls once types exist.
//!
//! Everything here is **pure**: no row performs an effect, so none appears in an
//! effect row and none needs a capability (§9.4). Reaching the outside world stays
//! the business of effects and capabilities, never of a library function.

/// What a method can be called on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Receiver {
    /// Text.
    Str,
    /// A list.
    List,
    /// A map.
    Map,
    /// A whole number.
    Int,
    /// A floating-point number.
    Float,
    /// An `Option`.
    Option,
    /// A `Result`.
    Result,
    /// Who a run acts as (§9.5).
    Principal,
    /// Any value at all (`to_str`).
    Any,
}

/// What a call gives back, in kind: nothing, an `Option`, a `Result`, or some other
/// value. A row's signature says the same in full; this is the part the checker can
/// rely on for a call whose receiver states no type, where every built-in by that name
/// agrees — `counts = counts.set(…)` keeps nothing, `m.get(k).to_str()` renders
/// `Some(…)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Returns {
    /// `()`: the call is made for what it does — `xs.push(x)`, `io.print(line)`.
    Nothing,
    /// `Some(value)` or `None`.
    Option,
    /// `Ok(value)` or `Err(why)`.
    Result,
    /// Any other value.
    Value,
}

/// One built-in method.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Method {
    /// What it is called on.
    pub receiver: Receiver,
    /// Its name.
    pub name: &'static str,
    /// The accepted argument counts, excluding the receiver.
    pub arity: &'static [usize],
    /// Whether the method modifies its receiver in place (`xs.push(x)`), which then
    /// has to be a `var` binding or a field of one.
    pub mutating: bool,
    /// What it gives back.
    pub returns: Returns,
    /// Its type, as [`crate::ty::Signature`] reads it: `(Int) -> Option[T]`.
    pub sig: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
}

/// One built-in function, called by a dotted path (`json.parse`) or a bare name
/// (`range`).
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Function {
    /// How it is called: `json.parse`, or a bare name.
    pub path: &'static str,
    /// The accepted argument counts.
    pub arity: &'static [usize],
    /// Its type: `(Str) -> Result[?, Str]`.
    pub sig: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
}

const fn pure(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    sig: &'static str,
    summary: &'static str,
) -> Method {
    Method {
        receiver,
        name,
        arity,
        mutating: false,
        returns: Returns::Value,
        sig,
        summary,
    }
}

/// A pure method that answers `Some(…)` or `None`.
const fn maybe(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    sig: &'static str,
    summary: &'static str,
) -> Method {
    Method {
        returns: Returns::Option,
        ..pure(receiver, name, arity, sig, summary)
    }
}

/// A method that changes its receiver in place and gives back nothing.
const fn mutating(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    sig: &'static str,
    summary: &'static str,
) -> Method {
    Method {
        receiver,
        name,
        arity,
        mutating: true,
        returns: Returns::Nothing,
        sig,
        summary,
    }
}

/// A method called for what it does elsewhere, which gives back nothing and leaves its
/// receiver as it was: `revoke`.
const fn acting(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    sig: &'static str,
    summary: &'static str,
) -> Method {
    Method {
        returns: Returns::Nothing,
        ..pure(receiver, name, arity, sig, summary)
    }
}

/// A method that changes its receiver in place and gives back what it took out.
const fn taking(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    returns: Returns,
    sig: &'static str,
    summary: &'static str,
) -> Method {
    Method {
        returns,
        ..mutating(receiver, name, arity, sig, summary)
    }
}

use Receiver::{Any, Float, Int, List, Map, Str};

/// Every built-in method.
pub const METHODS: &[Method] = &[
    // --- Str (indices and lengths count characters, not bytes) ---
    pure(Str, "len", &[0], "() -> Int",
        "number of characters"),
    pure(
        Str,
        "is_empty",
        &[0],
        "() -> Bool",
        "whether the string has no characters",
    ),
    pure(Str, "upper", &[0], "() -> Str",
        "upper-cased copy"),
    pure(Str, "lower", &[0], "() -> Str",
        "lower-cased copy"),
    pure(
        Str,
        "trim",
        &[0],
        "() -> Str",
        "copy without leading and trailing whitespace",
    ),
    pure(
        Str,
        "split",
        &[1],
        "(Str) -> List[Str]",
        "pieces between occurrences of a separator",
    ),
    pure(Str, "lines", &[0], "() -> List[Str]",
        "the lines, without their line endings"),
    pure(Str, "words", &[0], "() -> List[Str]",
        "the runs of non-whitespace characters"),
    pure(
        Str,
        "chars",
        &[0],
        "() -> List[Str]",
        "the characters, each as a one-character string",
    ),
    pure(Str, "contains", &[1], "(Str) -> Bool",
        "whether a substring occurs"),
    pure(
        Str,
        "starts_with",
        &[1],
        "(Str) -> Bool",
        "whether the string begins with a prefix",
    ),
    pure(
        Str,
        "ends_with",
        &[1],
        "(Str) -> Bool",
        "whether the string ends with a suffix",
    ),
    maybe(
        Str,
        "find",
        &[1],
        "(Str) -> Option[Int]",
        "Some(index) of the first occurrence, or None",
    ),
    pure(Str, "replace", &[2], "(Str, Str) -> Str",
        "copy with every occurrence replaced"),
    pure(Str, "repeat", &[1], "(Int) -> Str",
        "the string repeated n times"),
    pure(Str, "slice", &[1, 2], "(Int, Int) -> Str",
        "characters from start (to end)"),
    maybe(
        Str,
        "to_int",
        &[0],
        "() -> Option[Int]",
        "Some(integer) if the text is one, else None",
    ),
    maybe(
        Str,
        "to_float",
        &[0],
        "() -> Option[Float]",
        "Some(float) if the text is one, else None",
    ),
    // --- List ---
    pure(List, "len", &[0], "() -> Int",
        "number of items"),
    pure(List, "is_empty", &[0], "() -> Bool",
        "whether the list has no items"),
    maybe(List, "get", &[1], "(Int) -> Option[T]",
        "Some(item) at an index, or None"),
    maybe(List, "first", &[0], "() -> Option[T]",
        "Some(first item), or None"),
    maybe(List, "last", &[0], "() -> Option[T]",
        "Some(last item), or None"),
    pure(List, "contains", &[1], "(T) -> Bool",
        "whether an equal item occurs"),
    maybe(
        List,
        "index_of",
        &[1],
        "(T) -> Option[Int]",
        "Some(index) of the first equal item, or None",
    ),
    pure(
        List,
        "join",
        &[1],
        "(Str) -> Str",
        "the items rendered and joined by a separator",
    ),
    pure(List, "slice", &[1, 2], "(Int, Int) -> List[T]",
        "items from start (to end)"),
    pure(List, "take", &[1], "(Int) -> List[T]",
        "the first n items"),
    pure(List, "skip", &[1], "(Int) -> List[T]",
        "all but the first n items"),
    pure(List, "sorted", &[0], "() -> List[T]",
        "a sorted copy"),
    pure(List, "reversed", &[0], "() -> List[T]",
        "a reversed copy"),
    pure(List, "sum", &[0], "() -> T",
        "the sum of numeric items"),
    maybe(List, "min", &[0], "() -> Option[T]",
        "Some(smallest item), or None"),
    maybe(List, "max", &[0], "() -> Option[T]",
        "Some(largest item), or None"),
    pure(List, "map", &[1], "(fn(T) -> U) -> List[U]",
        "each item passed through a function"),
    pure(
        List,
        "filter",
        &[1],
        "(fn(T) -> Bool) -> List[T]",
        "the items a predicate function accepts",
    ),
    pure(List, "any", &[1], "(fn(T) -> Bool) -> Bool",
        "whether a predicate accepts some item"),
    pure(List, "all", &[1], "(fn(T) -> Bool) -> Bool",
        "whether a predicate accepts every item"),
    pure(List, "sorted_by", &[1], "(fn(T) -> ?) -> List[T]",
        "a copy sorted by a key function"),
    mutating(List, "push", &[1], "(T) -> Unit",
        "append an item"),
    taking(
        List,
        "pop",
        &[0],
        Returns::Option,
        "() -> Option[T]",
        "remove and return Some(last item), or None",
    ),
    mutating(List, "insert", &[2], "(Int, T) -> Unit",
        "insert an item at an index"),
    taking(
        List,
        "remove",
        &[1],
        Returns::Value,
        "(Int) -> T",
        "remove and return the item at an index",
    ),
    mutating(List, "set", &[2], "(Int, T) -> Unit",
        "replace the item at an index"),
    mutating(List, "extend", &[1], "(List[T]) -> Unit",
        "append every item of another list"),
    mutating(List, "sort", &[0], "() -> Unit",
        "sort in place"),
    mutating(List, "reverse", &[0], "() -> Unit",
        "reverse in place"),
    mutating(List, "clear", &[0], "() -> Unit",
        "remove every item"),
    // --- Map (keys are Bool, Int, or Str; iteration is in key order) ---
    pure(Map, "len", &[0], "() -> Int",
        "number of entries"),
    pure(Map, "is_empty", &[0], "() -> Bool",
        "whether the map has no entries"),
    maybe(Map, "get", &[1], "(K) -> Option[V]",
        "Some(value) for a key, or None"),
    pure(Map, "get_or", &[2], "(K, V) -> V",
        "the value for a key, or a default"),
    pure(Map, "contains", &[1], "(K) -> Bool",
        "whether a key is present"),
    pure(Map, "keys", &[0], "() -> List[K]",
        "the keys, in order"),
    pure(Map, "values", &[0], "() -> List[V]",
        "the values, in key order"),
    pure(Map, "entries", &[0], "() -> List[List[?]]",
        "[key, value] pairs, in key order"),
    mutating(Map, "set", &[2], "(K, V) -> Unit",
        "insert or replace the value for a key"),
    taking(
        Map,
        "remove",
        &[1],
        Returns::Option,
        "(K) -> Option[V]",
        "remove a key, returning Some(its value) or None",
    ),
    mutating(Map, "clear", &[0], "() -> Unit",
        "remove every entry"),
    // --- Numbers ---
    pure(Int, "abs", &[0], "() -> Int",
        "absolute value (checked)"),
    pure(Int, "min", &[1], "(Int) -> Int",
        "the smaller of two integers"),
    pure(Int, "max", &[1], "(Int) -> Int",
        "the larger of two integers"),
    pure(Int, "pow", &[1], "(Int) -> Int",
        "raised to a non-negative power (checked)"),
    pure(Int, "to_float", &[0], "() -> Float",
        "the same number as a float"),
    pure(Float, "abs", &[0], "() -> Float",
        "absolute value"),
    pure(Float, "floor", &[0], "() -> Int",
        "largest integer not above, as an Int"),
    pure(Float, "ceil", &[0], "() -> Int",
        "smallest integer not below, as an Int"),
    pure(Float, "round", &[0], "() -> Int",
        "nearest integer, as an Int"),
    pure(Float, "sqrt", &[0], "() -> Float",
        "square root"),
    pure(Float, "min", &[1], "(Float) -> Float",
        "the smaller of two floats"),
    pure(Float, "max", &[1], "(Float) -> Float",
        "the larger of two floats"),
    // --- Option / Result ---
    pure(
        Receiver::Option,
        "is_some",
        &[0],
        "() -> Bool",
        "whether a value is present",
    ),
    pure(
        Receiver::Option,
        "is_none",
        &[0],
        "() -> Bool",
        "whether no value is present",
    ),
    pure(
        Receiver::Option,
        "unwrap_or",
        &[1],
        "(T) -> T",
        "the value, or a default",
    ),
    pure(
        Receiver::Option,
        "unwrap",
        &[0],
        "() -> T",
        "the value; a runtime error on None",
    ),
    pure(Receiver::Result, "is_ok", &[0], "() -> Bool",
        "whether this is Ok"),
    pure(Receiver::Result, "is_err", &[0], "() -> Bool",
        "whether this is Err"),
    pure(
        Receiver::Result,
        "unwrap_or",
        &[1],
        "(T) -> T",
        "the Ok value, or a default",
    ),
    pure(
        Receiver::Result,
        "unwrap",
        &[0],
        "() -> T",
        "the Ok value; a runtime error on Err",
    ),
    maybe(Receiver::Result, "ok", &[0], "() -> Option[T]",
        "Some(Ok value), or None"),
    maybe(Receiver::Result, "err", &[0], "() -> Option[E]",
        "Some(Err value), or None"),
    // --- Principal (§9.5): who a run acts as. The interpreter runs these, since it
    // keeps which principals have been revoked. ---
    pure(
        Receiver::Principal,
        "derive",
        &[1],
        "(Str) -> Principal",
        "a principal derived from this one: me.derive(\"agent:patchbot\")",
    ),
    acting(
        Receiver::Principal,
        "revoke",
        &[0],
        "() -> Unit",
        "revoke this principal and every one derived from it; only code acting as a principal it was derived from may",
    ),
    pure(
        Receiver::Principal,
        "is_revoked",
        &[0],
        "() -> Bool",
        "whether this principal, or one it was derived from, has been revoked",
    ),
    pure(
        Receiver::Principal,
        "chain",
        &[0],
        "() -> Str",
        "the chain, root first: human:satchel/agent:patchbot",
    ),
    pure(
        Receiver::Principal,
        "kind",
        &[0],
        "() -> Str",
        "human, service, agent, or model",
    ),
    pure(
        Receiver::Principal,
        "name",
        &[0],
        "() -> Str",
        "the name, without the kind or a model's version",
    ),
    maybe(
        Receiver::Principal,
        "version",
        &[0],
        "() -> Option[Str]",
        "Some(a model's version), or None",
    ),
    pure(
        Receiver::Principal,
        "id",
        &[0],
        "() -> Str",
        "the identity: a hash committing to the whole lineage",
    ),
    // --- Anything ---
    pure(Any, "to_str", &[0], "() -> Str",
        "the value rendered as text"),
];

/// Every built-in function.
pub const FUNCTIONS: &[Function] = &[
    Function {
        path: "range",
        arity: &[1, 2],
        sig: "(Int, Int) -> List[Int]",
        summary: "the integers [0, n) or [start, end) as a list",
    },
    Function {
        path: "Map.new",
        arity: &[0],
        sig: "() -> Map[?, ?]",
        summary: "an empty map",
    },
    Function {
        path: "Map.from",
        arity: &[1],
        sig: "(List[?]) -> Map[?, ?]",
        summary: "a map from a list of [key, value] pairs",
    },
    Function {
        path: "json.parse",
        arity: &[1],
        sig: "(Str) -> Result[?, Str]",
        summary: "Ok(value) for JSON text, or Err(message)",
    },
    Function {
        path: "json.stringify",
        arity: &[1],
        sig: "(?) -> Str",
        summary: "compact JSON text for a value",
    },
    Function {
        path: "json.pretty",
        arity: &[1],
        sig: "(?) -> Str",
        summary: "indented JSON text for a value",
    },
    // The toolchain as pure functions (§16.5): they compute, reach nothing, and
    // perform no effect.
    Function {
        path: "wyrd.check",
        arity: &[1],
        sig: "(Str) -> Map[Str, ?]",
        summary: "check a source text: {diagnostics, holes, hole_names, unwritten, definitions}, each diagnostic with its place and repair",
    },
    Function {
        path: "wyrd.run",
        arity: &[2],
        sig: "(Str, Str) -> Result[Map[Str, ?], Map[Str, ?]]",
        summary: "check and run a source text from an entry point in a world that grants nothing: Ok({value, output}), or Err(diagnostic) as wyrd.check gives one: {code, message, line, column, repair}",
    },
    Function {
        path: "wyrd.hash",
        arity: &[1],
        sig: "(Str) -> Str",
        summary: "the BLAKE3 hash of a text, in hex: the name a journal gives the same bytes",
    },
    // How an actor's supervisor answers its failure (§13.6, M24): policies are values,
    // given to `Actor.spawn`.
    Function {
        path: "Supervisor.restart",
        arity: &[1],
        sig: "(Int) -> Supervisor",
        summary: "restart an actor that fails, from its first state, up to the given number of times; then escalate",
    },
    Function {
        path: "Supervisor.stop",
        arity: &[0],
        sig: "() -> Supervisor",
        summary: "stop an actor that fails: messages sent to it afterwards are not delivered",
    },
    Function {
        path: "Supervisor.escalate",
        arity: &[0],
        sig: "() -> Supervisor",
        summary: "pass an actor's failure to the actor that spawned it, or from the top to the run",
    },
];

/// The built-in function at a dotted path, if there is one.
#[must_use]
pub fn function(path: &str) -> Option<&'static Function> {
    FUNCTIONS.iter().find(|f| f.path == path)
}

/// Whether some built-in method by this name modifies its receiver.
#[must_use]
pub fn is_mutating_method(name: &str) -> bool {
    METHODS.iter().any(|m| m.mutating && m.name == name)
}

/// What the built-in calls named `name` that take `arity` arguments give back: every
/// method by that name, on any receiver, and every prelude capability's operation by
/// it. Where a receiver states no type the checker cannot tell which one a call is on,
/// so it can rely on the answer only when every candidate gives back the same kind.
/// Empty when nothing built in has that name and arity.
#[must_use]
pub fn returns(name: &str, arity: usize) -> std::collections::BTreeSet<Returns> {
    let methods = METHODS
        .iter()
        .filter(|m| m.name == name && m.arity.contains(&arity))
        .map(|m| m.returns);
    let operations = CAPABILITIES
        .iter()
        .flat_map(|c| c.operations)
        .filter(|op| op.name == name && op.arity.contains(&arity))
        .map(|op| op.returns);
    methods.chain(operations).collect()
}

/// Whether some built-in method, on any receiver, has this name.
#[must_use]
pub fn is_method(name: &str) -> bool {
    METHODS.iter().any(|m| m.name == name)
}

// --- What a method does with the labels on what it is given (§11.3) ----------------
//
// One table for the two readers of it. The interpreter joins and keeps labels by it as
// a run goes (M31, ADR-0036), and the checker follows the labels a program declares by
// it (M33, ADR-0042). Kept here, as data, the two cannot come to disagree.

/// How a prelude method treats what it is given, for its labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Treats {
    /// It computes from its receiver and arguments, so its result carries every label
    /// in them.
    Reads,
    /// It moves values, or reads only a container's shape. Its result keeps the labels
    /// of what it moved and adds the receiver's own labels and its arguments'. The
    /// argument at `kept`, if there is one, is moved as it is and adds nothing.
    Moves {
        /// The argument moved as it is, if there is one.
        kept: Option<usize>,
    },
}

/// The prelude methods that move values or read only a shape, by the kind of value they
/// are called on, each with the argument it moves as it is, if it has one. A method not
/// here reads what it is given, which is the safe way to be wrong.
pub const MOVES: &[(Receiver, &str, Option<usize>)] = &[
    (Receiver::List, "get", None),
    (Receiver::List, "first", None),
    (Receiver::List, "last", None),
    (Receiver::List, "slice", None),
    (Receiver::List, "take", None),
    (Receiver::List, "skip", None),
    (Receiver::List, "reversed", None),
    (Receiver::List, "len", None),
    (Receiver::List, "is_empty", None),
    (Receiver::Map, "get", None),
    (Receiver::Map, "get_or", Some(1)),
    (Receiver::Map, "contains", None),
    (Receiver::Map, "keys", None),
    (Receiver::Map, "values", None),
    (Receiver::Map, "entries", None),
    (Receiver::Map, "len", None),
    (Receiver::Map, "is_empty", None),
    (Receiver::Option, "unwrap", None),
    (Receiver::Option, "unwrap_or", Some(0)),
    (Receiver::Option, "is_some", None),
    (Receiver::Option, "is_none", None),
    (Receiver::Result, "unwrap", None),
    (Receiver::Result, "unwrap_or", Some(0)),
    (Receiver::Result, "ok", None),
    (Receiver::Result, "err", None),
    (Receiver::Result, "is_ok", None),
    (Receiver::Result, "is_err", None),
];

/// How the prelude method `name`, on a value of the kind `receiver`, treats what it is
/// given.
#[must_use]
pub fn treats(receiver: Receiver, name: &str) -> Treats {
    MOVES
        .iter()
        .find(|(on, method, _)| *on == receiver && *method == name)
        .map_or(Treats::Reads, |&(_, _, kept)| Treats::Moves { kept })
}

/// The operations of the prelude's capabilities that send data out of a run, by
/// capability and name: a file written, every request, a model call. A run holds the
/// labels on what one is given to the operator's clearances (§11.3, ADR-0036), and
/// `wyrd audit` lists the calls of them a module makes (ADR-0042).
pub const SINKS: &[(&str, &str)] = &[
    ("Fs", "write"),
    ("Net", "get"),
    ("Net", "post"),
    ("Net", "put"),
    ("Net", "patch"),
    ("Net", "delete"),
    ("Model", "complete"),
    ("Model", "extract"),
];

/// Whether `operation` of the prelude capability `capability` sends data out of a run.
#[must_use]
pub fn is_sink(capability: &str, operation: &str) -> bool {
    SINKS.contains(&(capability, operation))
}

/// One ambient effect operation, written `<effect>.<op>(args)`: `random.next_int(6)`,
/// `io.print(line)`.
///
/// Unlike everything above, these *do* perform effects, and the effect is the point.
/// The checker reads this table to infer which effects a body performs; the
/// interpreter's outermost handler answers exactly these operations (§9.3). None of
/// them is ambient authority (§9.4): `clock` and `random` are virtual unless a handler
/// says otherwise, and `io.print` writes to the run's captured output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Operation {
    /// The dotted call path, e.g. `random.next_u64`.
    pub path: &'static str,
    /// The effect it belongs to, as it appears in a `uses` row.
    pub effect: &'static str,
    /// How many arguments it takes.
    pub arity: usize,
    /// What it gives back.
    pub returns: Returns,
    /// Its type: `(Int) -> Int`. A handler that answers it resumes with a value of the
    /// type it gives back.
    pub sig: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
}

/// The ambient operations. `clock`, `random`, and `env` are the ambient observations
/// of the core vocabulary, virtualizable by handler (§13.8), which is what makes seeded
/// replay work; `io.print` is console output, an effect like any other external
/// interaction. `env` is empty unless the operator names a variable for the run: there
/// is no `getenv` to sneak past, only the effect and what answers it.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        path: "env.get",
        effect: "env",
        arity: 1,
        returns: Returns::Option,
        sig: "(Str) -> Option[Str]",
        summary: "Some(value) of an environment variable the operator passed, else None",
    },
    Operation {
        path: "random.next_u64",
        effect: "random",
        arity: 0,
        returns: Returns::Value,
        sig: "() -> Int",
        summary: "a uniformly random non-negative integer",
    },
    Operation {
        path: "random.next_int",
        effect: "random",
        arity: 1,
        returns: Returns::Value,
        sig: "(Int) -> Int",
        summary: "a uniformly random integer in [0, bound)",
    },
    Operation {
        path: "clock.now",
        effect: "clock",
        arity: 0,
        returns: Returns::Value,
        sig: "() -> Int",
        summary: "the current time in milliseconds",
    },
    Operation {
        path: "clock.sleep",
        effect: "clock",
        arity: 1,
        returns: Returns::Nothing,
        sig: "(Int) -> Unit",
        summary: "wait the given milliseconds (0 to 600000): really with --real-clock, on the run's own clock otherwise",
    },
    Operation {
        path: "io.print",
        effect: "io.print",
        arity: 1,
        returns: Returns::Nothing,
        sig: "(?) -> Unit",
        summary: "write one line of output",
    },
    // Actors (§13.6, M24): each a mailbox, a state, a behavior, and a supervision policy,
    // run by the run's own scheduler on one thread. Making one, messaging it, and running
    // them are the `spawn` effect. None of it reaches the world: an actor reaches only
    // what its behavior holds, through the broker like any other code.
    Operation {
        path: "Actor.spawn",
        effect: "spawn",
        arity: 4,
        returns: Returns::Value,
        sig: "(Str, fn(?, ?) -> ?, ?, Supervisor) -> Actor",
        summary: "make an actor from its name, its behavior (state, message) -> state, its first state, and its supervision policy; a name another actor has is given a number, `worker#2`",
    },
    Operation {
        path: "Actor.send",
        effect: "spawn",
        arity: 2,
        returns: Returns::Nothing,
        sig: "(Actor, ?) -> Unit",
        summary: "put a message in an actor's mailbox, to be delivered when the run's actors run",
    },
    Operation {
        path: "Actor.run",
        effect: "spawn",
        arity: 0,
        returns: Returns::Value,
        sig: "() -> Int",
        summary: "deliver every message in the mailboxes, in the order sent, until none is left; how many were delivered",
    },
    Operation {
        path: "Actor.state",
        effect: "spawn",
        arity: 1,
        returns: Returns::Value,
        sig: "(Actor) -> ?",
        summary: "an actor's state now",
    },
    Operation {
        path: "Actor.status",
        effect: "spawn",
        arity: 1,
        returns: Returns::Value,
        sig: "(Actor) -> Str",
        summary: "`running`, `stopped` (its supervisor stopped it), or `failed` (it escalated)",
    },
    // A supervisor that waits before a restart waits on the run's clock, so making one is
    // the `clock` effect, as `clock.sleep` is.
    Operation {
        path: "Supervisor.backoff",
        effect: "clock",
        arity: 2,
        returns: Returns::Value,
        sig: "(Int, Int) -> Supervisor",
        summary: "restart an actor that fails, from its first state, up to the given number of times, waiting the given milliseconds on the run's clock before the first restart and twice as long before each one after; then escalate",
    },
];

/// The ambient operation at a dotted path, if there is one.
#[must_use]
pub fn operation(path: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|op| op.path == path)
}

/// One operation of a prelude capability, called on a value of it: `fs.read(path)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CapabilityOperation {
    /// Its name: `read`, in `fs.read(path)`.
    pub name: &'static str,
    /// The accepted argument counts, excluding the capability itself.
    pub arity: &'static [usize],
    /// The effect performing it charges to a `uses` row.
    pub effect: &'static str,
    /// What it gives back.
    pub returns: Returns,
    /// Its type: `(Str) -> Result[Str, Str]`.
    pub sig: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
}

/// A capability the prelude declares: authority over part of the world, as a value
/// (§9.4). A program cannot make one. The entry point receives it from the operator's
/// grant, and everything downstream receives it as an argument. Its operations are the
/// only way a program reaches the filesystem or the network, and the broker checks
/// every one against what was granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Capability {
    /// The capability's type name.
    pub name: &'static str,
    /// The grant that supplies it: `--grant <grant>=…`. Also the name of the field of
    /// `RootCaps` holding it.
    pub grant: &'static str,
    /// The name a repair gives a parameter holding it: the grant's, unless a function
    /// by that name is how it is used (`declassify`), which the parameter would hide.
    pub holder: &'static str,
    /// What `narrow` takes by name on a value of it: `net.narrow(hosts: […])`.
    pub narrow_by: &'static [&'static str],
    /// Its operations.
    pub operations: &'static [CapabilityOperation],
    /// What it is authority over, in a line.
    pub summary: &'static str,
}

/// The prelude's capabilities. Reads and writes are different effects (Appendix B), so
/// a function that only reads says so in its row.
pub const CAPABILITIES: &[Capability] = &[
    Capability {
        name: "Fs",
        grant: "fs",
        holder: "fs",
        narrow_by: &["dir"],
        summary: "files beneath the directories the operator granted",
        operations: &[
            CapabilityOperation {
                name: "read",
                arity: &[1],
                effect: "io.fs.read",
                returns: Returns::Result,
                sig: "(Str) -> Result[Str, Str]",
                summary: "Ok(text) of a UTF-8 file, or Err(message)",
            },
            CapabilityOperation {
                name: "write",
                arity: &[2],
                effect: "io.fs.write",
                returns: Returns::Result,
                sig: "(Str, Str) -> Result[Unit, Str]",
                summary: "write text to a file, creating it and its directories; Ok(()) or Err(message)",
            },
            CapabilityOperation {
                name: "list",
                arity: &[1],
                effect: "io.fs.read",
                returns: Returns::Result,
                sig: "(Str) -> Result[List[Str], Str]",
                summary: "Ok(names) of a directory's entries, sorted, directories ending in `/`; or Err(message)",
            },
            CapabilityOperation {
                name: "exists",
                arity: &[1],
                effect: "io.fs.read",
                returns: Returns::Value,
                sig: "(Str) -> Bool",
                summary: "whether a file or directory is there",
            },
        ],
    },
    Capability {
        name: "Net",
        grant: "net",
        holder: "net",
        narrow_by: &["hosts", "methods"],
        summary: "HTTP to the hosts the operator granted, by the methods they allowed",
        operations: &[
            CapabilityOperation {
                name: "get",
                arity: &[1, 2],
                effect: "io.net",
                returns: Returns::Result,
                sig: "(Str, Map[?, ?]) -> Result[Response, Str]",
                summary: "HTTP GET of a URL, with optional headers; Ok(Response) or Err(message)",
            },
            CapabilityOperation {
                name: "post",
                arity: &[2, 3],
                effect: "io.net",
                returns: Returns::Result,
                sig: "(Str, ?, Map[?, ?]) -> Result[Response, Str]",
                summary: "HTTP POST of a body to a URL — text as it is, a map or a list as JSON — with optional headers; Ok(Response) or Err(message)",
            },
            CapabilityOperation {
                name: "put",
                arity: &[2, 3],
                effect: "io.net",
                returns: Returns::Result,
                sig: "(Str, ?, Map[?, ?]) -> Result[Response, Str]",
                summary: "HTTP PUT of a body to a URL — text as it is, a map or a list as JSON — with optional headers; Ok(Response) or Err(message)",
            },
            CapabilityOperation {
                name: "patch",
                arity: &[2, 3],
                effect: "io.net",
                returns: Returns::Result,
                sig: "(Str, ?, Map[?, ?]) -> Result[Response, Str]",
                summary: "HTTP PATCH of a body to a URL — text as it is, a map or a list as JSON — with optional headers; Ok(Response) or Err(message)",
            },
            CapabilityOperation {
                name: "delete",
                arity: &[1, 2],
                effect: "io.net",
                returns: Returns::Result,
                sig: "(Str, Map[?, ?]) -> Result[Response, Str]",
                summary: "HTTP DELETE of a URL, with optional headers; Ok(Response) or Err(message)",
            },
        ],
    },
    // A model call carries no tools: what comes back is text, or data checked against
    // a shape, and never authority (§14.5).
    Capability {
        name: "Model",
        grant: "model",
        holder: "model",
        narrow_by: &["models"],
        summary: "calls to the models the operator granted",
        operations: &[
            CapabilityOperation {
                name: "complete",
                arity: &[1, 2, 3],
                effect: "io.model",
                returns: Returns::Result,
                sig: "(Str, ?, ?) -> Result[Str, Str]",
                summary: "ask the model for text; `system: text` says what it is told first, `max_tokens: n` caps the answer; Ok(answer), or Err(message) if it failed, declined, or was cut off",
            },
            CapabilityOperation {
                name: "extract",
                arity: &[2, 3],
                effect: "io.model",
                returns: Returns::Result,
                sig: "(Str, Map[Str, ?], ?) -> Result[Map[Str, ?], Str]",
                summary: "read fields out of a text: the shape names each field and its type (\"Str\", \"Int\", \"Float\", \"Bool\", with `?` if it may be absent; `[shape]` for a list; a map for a nested one); Ok(map) holding exactly those fields, checked, or Err(message)",
            },
        ],
    },
    // Taking a label off a value is an act a person answers for (§11.3): it needs this
    // capability, which the operator grants for the labels it may take off, and every
    // use is written down with its reason. It reaches nothing outside the run.
    Capability {
        name: "Declassify",
        grant: "declassify",
        holder: "declassifier",
        narrow_by: &["labels"],
        summary: "taking the labels the operator granted off values, each time on the record with its reason",
        operations: &[CapabilityOperation {
            name: "declassify",
            arity: &[3],
            effect: "declassify",
            returns: Returns::Value,
            sig: "(?, List[Str], Str) -> ?",
            summary: "the value with every label taken off and the labels listed put on it, written down with the reason given; `declassify(value, to: {…}, using: d, reason: \"…\")` from `std.labels` is this call",
        }],
    },
];

/// A function a standard module provides. It is in scope only where a `use` imports
/// it, so a program that does not import it is checked and run exactly as before the
/// module existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StdFunction {
    /// The module it is imported from: `std.labels`.
    pub module: &'static str,
    /// Its name there.
    pub name: &'static str,
    /// The capability whose operation a call of it is: surface syntax and no more (§8.1).
    pub capability: &'static str,
    /// That operation.
    pub operation: &'static str,
    /// The arguments it takes by name after its first, which is given without one. The
    /// one in `receiver` is the capability; the others are the operation's, in order.
    pub named: &'static [&'static str],
    /// Which of `named` is the capability the operation is called on.
    pub receiver: &'static str,
    /// How a call is written.
    pub written: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
}

/// The standard modules' functions. One module, with one function, so far.
pub const STD: &[StdFunction] = &[StdFunction {
    module: "std.labels",
    name: "declassify",
    capability: "Declassify",
    operation: "declassify",
    named: &["to", "using", "reason"],
    receiver: "using",
    written: "declassify(value, to: {…}, using: d, reason: \"…\")",
    summary: "the value with every label taken off and the labels in `to` put on it: `using` is the `Declassify` that allows it, and `reason` is written down with it (§11.3)",
}];

/// The function `name` of the standard module `module`, if it has one.
#[must_use]
pub fn std_function(module: &str, name: &str) -> Option<&'static StdFunction> {
    STD.iter().find(|f| f.module == module && f.name == name)
}

/// What the standard module `module` provides, in name order: nothing, for a module the
/// toolchain does not know, whose imports are taken on trust.
#[must_use]
pub fn std_members(module: &str) -> Vec<&'static str> {
    let mut members: Vec<&'static str> = STD
        .iter()
        .filter(|f| f.module == module)
        .map(|f| f.name)
        .collect();
    members.sort_unstable();
    members
}

/// The HTTP methods a `Net` can make a request with, each with the operation that
/// makes it. A grant or a narrowing names methods from this list.
pub const HTTP_METHODS: &[(&str, &str)] = &[
    ("GET", "get"),
    ("POST", "post"),
    ("PUT", "put"),
    ("PATCH", "patch"),
    ("DELETE", "delete"),
];

/// The method `name` spells, in capitals, if it is one a `Net` can use.
#[must_use]
pub fn http_method(name: &str) -> Option<&'static str> {
    HTTP_METHODS
        .iter()
        .map(|(method, _)| *method)
        .find(|method| method.eq_ignore_ascii_case(name))
}

/// A provider of models the toolchain knows how to speak to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Provider {
    /// Its name in a grant: `--grant model=<name>/<model id>`.
    pub name: &'static str,
    /// Where its calls go, unless the operator says otherwise
    /// (`--grant model.endpoint=<name>=<url>`).
    pub endpoint: &'static str,
    /// What it is, in a few words.
    pub summary: &'static str,
}

/// The providers. One, so far: its name also says how a call is written on the wire.
pub const PROVIDERS: &[Provider] = &[Provider {
    name: "anthropic",
    endpoint: "https://api.anthropic.com/v1/messages",
    summary: "the Messages API",
}];

/// The provider called `name`, if the toolchain speaks to it.
#[must_use]
pub fn provider(name: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.name == name)
}

/// The prelude capability called `name`, if there is one.
#[must_use]
pub fn capability(name: &str) -> Option<&'static Capability> {
    CAPABILITIES.iter().find(|c| c.name == name)
}

/// The methods every capability value has, implemented by the broker (§9.4). `narrow`,
/// `metered`, and `read_only` derive a weaker capability of the same kind; `revoke`
/// kills one, and everything derived from it.
pub const GOVERNING_METHODS: &[&str] = &["narrow", "metered", "read_only", "revoke"];

/// A record type the prelude declares, with each field's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Record {
    /// The record's type name.
    pub name: &'static str,
    /// Field names and the names of their types, in declaration order.
    pub fields: &'static [(&'static str, &'static str)],
    /// What it holds, in a line.
    pub summary: &'static str,
}

/// The prelude's records.
pub const RECORDS: &[Record] = &[
    Record {
        name: "Response",
        fields: &[("status", "Int"), ("headers", "Map"), ("body", "Str")],
        summary: "an HTTP response; header names are lower-case",
    },
    Record {
        name: "RootCaps",
        fields: &[
            ("fs", "Fs"),
            ("net", "Net"),
            ("model", "Model"),
            ("declassify", "Declassify"),
        ],
        summary: "every prelude capability, each limited to what the operator granted",
    },
];

/// The prelude record called `name`, if there is one.
#[must_use]
pub fn record(name: &str) -> Option<&'static Record> {
    RECORDS.iter().find(|r| r.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_unique_per_receiver() {
        for (i, a) in METHODS.iter().enumerate() {
            for b in &METHODS[i + 1..] {
                assert!(
                    !(a.receiver == b.receiver && a.name == b.name),
                    "duplicate method {:?}.{}",
                    a.receiver,
                    a.name
                );
            }
        }
    }

    #[test]
    fn every_signature_is_read_and_agrees_with_its_row() {
        use crate::ty::{SigTy, Signature};
        let gives = |sig: &Signature| match sig.ret {
            SigTy::Unit => Returns::Nothing,
            SigTy::Option(_) => Returns::Option,
            SigTy::Result(..) => Returns::Result,
            _ => Returns::Value,
        };
        let read = |what: &str, text: &str| {
            Signature::parse(text)
                .unwrap_or_else(|| panic!("`{what}`: `{text}` is not a signature"))
        };
        for method in METHODS {
            let sig = read(method.name, method.sig);
            let most = method.arity.iter().copied().max().unwrap_or(0);
            assert_eq!(
                sig.params.len(),
                most,
                "{:?}.{}",
                method.receiver,
                method.name
            );
            assert_eq!(
                gives(&sig),
                method.returns,
                "{:?}.{}",
                method.receiver,
                method.name
            );
        }
        for function in FUNCTIONS {
            let sig = read(function.path, function.sig);
            let most = function.arity.iter().copied().max().unwrap_or(0);
            assert_eq!(sig.params.len(), most, "{}", function.path);
        }
        for operation in OPERATIONS {
            let sig = read(operation.path, operation.sig);
            assert_eq!(sig.params.len(), operation.arity, "{}", operation.path);
            assert_eq!(gives(&sig), operation.returns, "{}", operation.path);
        }
        for operation in CAPABILITIES.iter().flat_map(|c| c.operations) {
            let sig = read(operation.name, operation.sig);
            let most = operation.arity.iter().copied().max().unwrap_or(0);
            assert_eq!(sig.params.len(), most, "{}", operation.name);
            assert_eq!(gives(&sig), operation.returns, "{}", operation.name);
        }
    }

    #[test]
    fn a_method_that_gives_back_nothing_is_called_for_what_it_does() {
        // What lets `x = x.set(…)` be judged (W0210): the nothing assigned back is the
        // receiver's value lost. Every such method changes its receiver in place, but
        // for `revoke`, which acts on the run.
        for method in METHODS {
            if method.returns == Returns::Nothing {
                assert!(
                    method.mutating || method.name == "revoke",
                    "`{}` gives back nothing",
                    method.name
                );
            }
        }
        assert_eq!(returns("set", 2), [Returns::Nothing].into());
        assert_eq!(returns("get", 1), [Returns::Option, Returns::Result].into());
        // `to_float` is a value on an Int and an Option on a Str: undecided.
        assert_eq!(returns("to_float", 0).len(), 2);
        assert!(returns("frobnicate", 0).is_empty());
    }

    #[test]
    fn a_name_is_mutating_on_every_receiver_or_on_none() {
        // The checker decides mutation from the method name alone (it has no types
        // yet), so a name must not mutate on one receiver and not on another.
        for a in METHODS {
            for b in METHODS {
                if a.name == b.name {
                    assert_eq!(a.mutating, b.mutating, "`{}` is ambiguous", a.name);
                }
            }
        }
    }

    #[test]
    fn a_method_said_to_move_is_one_the_prelude_has_and_changes_nothing() {
        // The table a run and the checker both read (§11.3): each row names a method
        // its receiver has, one that leaves the receiver as it was (a method that
        // changes it is followed by a rule of its own), and the argument it keeps is
        // one it takes.
        for (i, &(receiver, name, kept)) in MOVES.iter().enumerate() {
            let method = METHODS
                .iter()
                .find(|m| m.receiver == receiver && m.name == name)
                .unwrap_or_else(|| panic!("{receiver:?}.{name} is not a method"));
            assert!(!method.mutating, "{receiver:?}.{name}");
            if let Some(kept) = kept {
                assert!(
                    method.arity.iter().any(|arity| kept < *arity),
                    "{receiver:?}.{name} takes no argument {kept}"
                );
            }
            assert!(
                !MOVES[i + 1..]
                    .iter()
                    .any(|&(on, other, _)| on == receiver && other == name),
                "{receiver:?}.{name} is listed twice"
            );
            assert_eq!(treats(receiver, name), Treats::Moves { kept });
        }
        // A method that is not listed reads what it is given: the safe way to be wrong.
        assert_eq!(treats(Receiver::Str, "upper"), Treats::Reads);
        assert_eq!(treats(Receiver::List, "contains"), Treats::Reads);
        assert_eq!(treats(Receiver::List, "no_such_method"), Treats::Reads);
    }

    #[test]
    fn the_sinks_are_the_operations_that_write_send_or_ask_a_model() {
        // What a run holds labels at and `wyrd audit` lists: each is an operation of a
        // prelude capability, charged to an effect that sends data out, and every
        // operation charged to such an effect is one.
        const SENDS: [&str; 3] = ["io.fs.write", "io.net", "io.model"];
        for (i, &(capability, operation)) in SINKS.iter().enumerate() {
            let known = super::capability(capability)
                .and_then(|c| c.operations.iter().find(|op| op.name == operation))
                .unwrap_or_else(|| panic!("`{capability}.{operation}` is no operation"));
            assert!(
                SENDS.contains(&known.effect),
                "`{capability}.{operation}` is charged to `{}`",
                known.effect
            );
            assert!(!SINKS[i + 1..].contains(&(capability, operation)));
            assert!(is_sink(capability, operation));
        }
        for capability in CAPABILITIES {
            for operation in capability.operations {
                assert_eq!(
                    is_sink(capability.name, operation.name),
                    SENDS.contains(&operation.effect),
                    "{}.{}",
                    capability.name,
                    operation.name
                );
            }
        }
        assert!(!is_sink("Fs", "read"));
        assert!(!is_sink("Declassify", "declassify"));
    }
}

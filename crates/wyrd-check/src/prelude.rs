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
    Str,
    List,
    Map,
    Int,
    Float,
    Option,
    Result,
    /// Who a run acts as (§9.5).
    Principal,
    /// Any value at all (`to_str`).
    Any,
}

/// One built-in method.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Method {
    pub receiver: Receiver,
    pub name: &'static str,
    /// The accepted argument counts, excluding the receiver.
    pub arity: &'static [usize],
    /// Whether the method modifies its receiver in place (`xs.push(x)`), which then
    /// has to be a `var` binding or a field of one.
    pub mutating: bool,
    pub summary: &'static str,
}

/// One built-in function, called by a dotted path (`json.parse`) or a bare name
/// (`range`).
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Function {
    pub path: &'static str,
    pub arity: &'static [usize],
    pub summary: &'static str,
}

const fn pure(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    summary: &'static str,
) -> Method {
    Method {
        receiver,
        name,
        arity,
        mutating: false,
        summary,
    }
}

const fn mutating(
    receiver: Receiver,
    name: &'static str,
    arity: &'static [usize],
    summary: &'static str,
) -> Method {
    Method {
        receiver,
        name,
        arity,
        mutating: true,
        summary,
    }
}

use Receiver::{Any, Float, Int, List, Map, Str};

/// Every built-in method.
pub const METHODS: &[Method] = &[
    // --- Str (indices and lengths count characters, not bytes) ---
    pure(Str, "len", &[0], "number of characters"),
    pure(
        Str,
        "is_empty",
        &[0],
        "whether the string has no characters",
    ),
    pure(Str, "upper", &[0], "upper-cased copy"),
    pure(Str, "lower", &[0], "lower-cased copy"),
    pure(
        Str,
        "trim",
        &[0],
        "copy without leading and trailing whitespace",
    ),
    pure(
        Str,
        "split",
        &[1],
        "pieces between occurrences of a separator",
    ),
    pure(Str, "lines", &[0], "the lines, without their line endings"),
    pure(Str, "words", &[0], "the runs of non-whitespace characters"),
    pure(
        Str,
        "chars",
        &[0],
        "the characters, each as a one-character string",
    ),
    pure(Str, "contains", &[1], "whether a substring occurs"),
    pure(
        Str,
        "starts_with",
        &[1],
        "whether the string begins with a prefix",
    ),
    pure(
        Str,
        "ends_with",
        &[1],
        "whether the string ends with a suffix",
    ),
    pure(
        Str,
        "find",
        &[1],
        "Some(index) of the first occurrence, or None",
    ),
    pure(Str, "replace", &[2], "copy with every occurrence replaced"),
    pure(Str, "repeat", &[1], "the string repeated n times"),
    pure(Str, "slice", &[1, 2], "characters from start (to end)"),
    pure(
        Str,
        "to_int",
        &[0],
        "Some(integer) if the text is one, else None",
    ),
    pure(
        Str,
        "to_float",
        &[0],
        "Some(float) if the text is one, else None",
    ),
    // --- List ---
    pure(List, "len", &[0], "number of items"),
    pure(List, "is_empty", &[0], "whether the list has no items"),
    pure(List, "get", &[1], "Some(item) at an index, or None"),
    pure(List, "first", &[0], "Some(first item), or None"),
    pure(List, "last", &[0], "Some(last item), or None"),
    pure(List, "contains", &[1], "whether an equal item occurs"),
    pure(
        List,
        "index_of",
        &[1],
        "Some(index) of the first equal item, or None",
    ),
    pure(
        List,
        "join",
        &[1],
        "the items rendered and joined by a separator",
    ),
    pure(List, "slice", &[1, 2], "items from start (to end)"),
    pure(List, "take", &[1], "the first n items"),
    pure(List, "skip", &[1], "all but the first n items"),
    pure(List, "sorted", &[0], "a sorted copy"),
    pure(List, "reversed", &[0], "a reversed copy"),
    pure(List, "sum", &[0], "the sum of numeric items"),
    pure(List, "min", &[0], "Some(smallest item), or None"),
    pure(List, "max", &[0], "Some(largest item), or None"),
    pure(List, "map", &[1], "each item passed through a function"),
    pure(
        List,
        "filter",
        &[1],
        "the items a predicate function accepts",
    ),
    pure(List, "any", &[1], "whether a predicate accepts some item"),
    pure(List, "all", &[1], "whether a predicate accepts every item"),
    pure(List, "sorted_by", &[1], "a copy sorted by a key function"),
    mutating(List, "push", &[1], "append an item"),
    mutating(
        List,
        "pop",
        &[0],
        "remove and return Some(last item), or None",
    ),
    mutating(List, "insert", &[2], "insert an item at an index"),
    mutating(
        List,
        "remove",
        &[1],
        "remove and return the item at an index",
    ),
    mutating(List, "set", &[2], "replace the item at an index"),
    mutating(List, "extend", &[1], "append every item of another list"),
    mutating(List, "sort", &[0], "sort in place"),
    mutating(List, "reverse", &[0], "reverse in place"),
    mutating(List, "clear", &[0], "remove every item"),
    // --- Map (keys are Bool, Int, or Str; iteration is in key order) ---
    pure(Map, "len", &[0], "number of entries"),
    pure(Map, "is_empty", &[0], "whether the map has no entries"),
    pure(Map, "get", &[1], "Some(value) for a key, or None"),
    pure(Map, "get_or", &[2], "the value for a key, or a default"),
    pure(Map, "contains", &[1], "whether a key is present"),
    pure(Map, "keys", &[0], "the keys, in order"),
    pure(Map, "values", &[0], "the values, in key order"),
    pure(Map, "entries", &[0], "[key, value] pairs, in key order"),
    mutating(Map, "set", &[2], "insert or replace the value for a key"),
    mutating(
        Map,
        "remove",
        &[1],
        "remove a key, returning Some(its value) or None",
    ),
    mutating(Map, "clear", &[0], "remove every entry"),
    // --- Numbers ---
    pure(Int, "abs", &[0], "absolute value (checked)"),
    pure(Int, "min", &[1], "the smaller of two integers"),
    pure(Int, "max", &[1], "the larger of two integers"),
    pure(Int, "pow", &[1], "raised to a non-negative power (checked)"),
    pure(Int, "to_float", &[0], "the same number as a float"),
    pure(Float, "abs", &[0], "absolute value"),
    pure(Float, "floor", &[0], "largest integer not above, as an Int"),
    pure(Float, "ceil", &[0], "smallest integer not below, as an Int"),
    pure(Float, "round", &[0], "nearest integer, as an Int"),
    pure(Float, "sqrt", &[0], "square root"),
    pure(Float, "min", &[1], "the smaller of two floats"),
    pure(Float, "max", &[1], "the larger of two floats"),
    // --- Option / Result ---
    pure(
        Receiver::Option,
        "is_some",
        &[0],
        "whether a value is present",
    ),
    pure(
        Receiver::Option,
        "is_none",
        &[0],
        "whether no value is present",
    ),
    pure(
        Receiver::Option,
        "unwrap_or",
        &[1],
        "the value, or a default",
    ),
    pure(
        Receiver::Option,
        "unwrap",
        &[0],
        "the value; a runtime error on None",
    ),
    pure(Receiver::Result, "is_ok", &[0], "whether this is Ok"),
    pure(Receiver::Result, "is_err", &[0], "whether this is Err"),
    pure(
        Receiver::Result,
        "unwrap_or",
        &[1],
        "the Ok value, or a default",
    ),
    pure(
        Receiver::Result,
        "unwrap",
        &[0],
        "the Ok value; a runtime error on Err",
    ),
    pure(Receiver::Result, "ok", &[0], "Some(Ok value), or None"),
    pure(Receiver::Result, "err", &[0], "Some(Err value), or None"),
    // --- Principal (§9.5): who a run acts as. The interpreter runs these, since it
    // keeps which principals have been revoked. ---
    pure(
        Receiver::Principal,
        "derive",
        &[1],
        "a principal derived from this one: me.derive(\"agent:patchbot\")",
    ),
    pure(
        Receiver::Principal,
        "revoke",
        &[0],
        "revoke this principal and every one derived from it; only code acting as a principal it was derived from may",
    ),
    pure(
        Receiver::Principal,
        "is_revoked",
        &[0],
        "whether this principal, or one it was derived from, has been revoked",
    ),
    pure(
        Receiver::Principal,
        "chain",
        &[0],
        "the chain, root first: human:satchel/agent:patchbot",
    ),
    pure(
        Receiver::Principal,
        "kind",
        &[0],
        "human, service, agent, or model",
    ),
    pure(
        Receiver::Principal,
        "name",
        &[0],
        "the name, without the kind or a model's version",
    ),
    pure(
        Receiver::Principal,
        "version",
        &[0],
        "Some(a model's version), or None",
    ),
    pure(
        Receiver::Principal,
        "id",
        &[0],
        "the identity: a hash committing to the whole lineage",
    ),
    // --- Anything ---
    pure(Any, "to_str", &[0], "the value rendered as text"),
];

/// Every built-in function.
pub const FUNCTIONS: &[Function] = &[
    Function {
        path: "range",
        arity: &[1, 2],
        summary: "the integers [0, n) or [start, end) as a list",
    },
    Function {
        path: "Map.new",
        arity: &[0],
        summary: "an empty map",
    },
    Function {
        path: "Map.from",
        arity: &[1],
        summary: "a map from a list of [key, value] pairs",
    },
    Function {
        path: "json.parse",
        arity: &[1],
        summary: "Ok(value) for JSON text, or Err(message)",
    },
    Function {
        path: "json.stringify",
        arity: &[1],
        summary: "compact JSON text for a value",
    },
    Function {
        path: "json.pretty",
        arity: &[1],
        summary: "indented JSON text for a value",
    },
    // The toolchain as pure functions (§16.5): they compute, reach nothing, and
    // perform no effect.
    Function {
        path: "wyrd.check",
        arity: &[1],
        summary: "check a source text: {diagnostics, holes, definitions}, each diagnostic with its place and repair",
    },
    Function {
        path: "wyrd.run",
        arity: &[2],
        summary: "check and run a source text from an entry point in a world that grants nothing: Ok({value, output}) or Err(why)",
    },
    Function {
        path: "wyrd.hash",
        arity: &[1],
        summary: "the BLAKE3 hash of a text, in hex: the name a journal gives the same bytes",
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

/// Whether some built-in method, on any receiver, has this name.
#[must_use]
pub fn is_method(name: &str) -> bool {
    METHODS.iter().any(|m| m.name == name)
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
    pub arity: usize,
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
        summary: "Some(value) of an environment variable the operator passed, else None",
    },
    Operation {
        path: "random.next_u64",
        effect: "random",
        arity: 0,
        summary: "a uniformly random non-negative integer",
    },
    Operation {
        path: "random.next_int",
        effect: "random",
        arity: 1,
        summary: "a uniformly random integer in [0, bound)",
    },
    Operation {
        path: "clock.now",
        effect: "clock",
        arity: 0,
        summary: "the current time in milliseconds",
    },
    Operation {
        path: "clock.sleep",
        effect: "clock",
        arity: 1,
        summary: "wait the given milliseconds (0 to 600000): really with --real-clock, on the run's own clock otherwise",
    },
    Operation {
        path: "io.print",
        effect: "io.print",
        arity: 1,
        summary: "write one line of output",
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
    pub name: &'static str,
    /// The accepted argument counts, excluding the capability itself.
    pub arity: &'static [usize],
    /// The effect performing it charges to a `uses` row.
    pub effect: &'static str,
    pub summary: &'static str,
}

/// A capability the prelude declares: authority over part of the world, as a value
/// (§9.4). A program cannot make one. The entry point receives it from the operator's
/// grant, and everything downstream receives it as an argument. Its operations are the
/// only way a program reaches the filesystem or the network, and the broker checks
/// every one against what was granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Capability {
    pub name: &'static str,
    /// The grant that supplies it: `--grant <grant>=…`. Also the conventional name of a
    /// parameter holding it.
    pub grant: &'static str,
    pub operations: &'static [CapabilityOperation],
    pub summary: &'static str,
}

/// The prelude's capabilities. Reads and writes are different effects (Appendix B), so
/// a function that only reads says so in its row.
pub const CAPABILITIES: &[Capability] = &[
    Capability {
        name: "Fs",
        grant: "fs",
        summary: "files beneath the directories the operator granted",
        operations: &[
            CapabilityOperation {
                name: "read",
                arity: &[1],
                effect: "io.fs.read",
                summary: "Ok(text) of a UTF-8 file, or Err(message)",
            },
            CapabilityOperation {
                name: "write",
                arity: &[2],
                effect: "io.fs.write",
                summary: "write text to a file, creating it and its directories; Ok(()) or Err(message)",
            },
            CapabilityOperation {
                name: "list",
                arity: &[1],
                effect: "io.fs.read",
                summary: "Ok(names) of a directory's entries, sorted, directories ending in `/`; or Err(message)",
            },
            CapabilityOperation {
                name: "exists",
                arity: &[1],
                effect: "io.fs.read",
                summary: "whether a file or directory is there",
            },
        ],
    },
    Capability {
        name: "Net",
        grant: "net",
        summary: "HTTP to the hosts the operator granted",
        operations: &[
            CapabilityOperation {
                name: "get",
                arity: &[1, 2],
                effect: "io.net",
                summary: "HTTP GET of a URL, with optional headers; Ok(Response) or Err(message)",
            },
            CapabilityOperation {
                name: "post",
                arity: &[2, 3],
                effect: "io.net",
                summary: "HTTP POST of a text body to a URL, with optional headers; Ok(Response) or Err(message)",
            },
        ],
    },
];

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
    pub name: &'static str,
    /// Field names and the names of their types, in declaration order.
    pub fields: &'static [(&'static str, &'static str)],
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
        fields: &[("fs", "Fs"), ("net", "Net")],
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
}

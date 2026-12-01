//! Names other languages use for things Wyrd has, as data.
//!
//! A model writing Wyrd brings the habits of the languages it learned first: `print(…)`,
//! `null`, `xs.length()`, `len(xs)`, `json.loads(…)`. Each row maps one such name to
//! the Wyrd one, so the checker answers the habit with an exact repair rather than a
//! bare "not defined" (§6.3). The rows are literal on purpose; a near-miss spelling is
//! found by edit distance instead (see `names`).

use crate::prelude::{self, Receiver};

/// A name another language uses, and the Wyrd name for the same thing.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Alias {
    /// The other language's name.
    pub foreign: &'static str,
    /// The Wyrd name for the same thing.
    pub wyrd: &'static str,
}

const fn alias(foreign: &'static str, wyrd: &'static str) -> Alias {
    Alias { foreign, wyrd }
}

/// Names, bare or dotted, written where Wyrd spells the same thing differently: the
/// callee of a call, or a value.
pub const NAMES: &[Alias] = &[
    alias("print", "io.print"),
    alias("println", "io.print"),
    alias("puts", "io.print"),
    alias("console.log", "io.print"),
    alias("fmt.Println", "io.print"),
    alias("System.out.println", "io.print"),
    alias("null", "None"),
    alias("nil", "None"),
    alias("NULL", "None"),
    alias("undefined", "None"),
    alias("True", "true"),
    alias("TRUE", "true"),
    alias("False", "false"),
    alias("FALSE", "false"),
    alias("JSON.parse", "json.parse"),
    alias("JSON.stringify", "json.stringify"),
    alias("json.loads", "json.parse"),
    alias("json.dumps", "json.stringify"),
    alias("HashMap.new", "Map.new"),
    alias("BTreeMap.new", "Map.new"),
    alias("Map.empty", "Map.new"),
    alias("Map.create", "Map.new"),
    alias("Map.of", "Map.from"),
    alias("Map.from_list", "Map.from"),
    alias("Map.from_pairs", "Map.from"),
    alias("Map.fromEntries", "Map.from"),
];

/// Functions other languages call where Wyrd has a method on the first argument:
/// `str(n)` is `n.to_str()`. A free call whose name *is* a prelude method (`len(xs)`)
/// is rewritten the same way without needing a row.
pub const FUNCTIONS_AS_METHODS: &[Alias] = &[
    alias("str", "to_str"),
    alias("String", "to_str"),
    // OCaml's and Elm's conversions, and the spelling a model invents from them.
    alias("int_to_str", "to_str"),
    alias("int_to_string", "to_str"),
    alias("string_of_int", "to_str"),
    alias("float_to_str", "to_str"),
    alias("string_of_float", "to_str"),
    alias("int", "to_int"),
    alias("parseInt", "to_int"),
    alias("float", "to_float"),
    alias("parseFloat", "to_float"),
    alias("Math.abs", "abs"),
    alias("Math.max", "max"),
    alias("Math.min", "min"),
    alias("Math.floor", "floor"),
    alias("Math.ceil", "ceil"),
    alias("Math.round", "round"),
    alias("Math.sqrt", "sqrt"),
    alias("math.sqrt", "sqrt"),
    alias("math.floor", "floor"),
    alias("math.ceil", "ceil"),
    // A type's name used as a namespace of conversions: `Str.from(n)` is `n.to_str()`.
    alias("Str.from", "to_str"),
    alias("String.from", "to_str"),
    alias("String.valueOf", "to_str"),
    alias("Integer.toString", "to_str"),
    alias("Int.parse", "to_int"),
    alias("Int.from_str", "to_int"),
    alias("Integer.parseInt", "to_int"),
    alias("Float.parse", "to_float"),
    alias("Float.from_str", "to_float"),
    alias("Double.parseDouble", "to_float"),
];

/// Method names other languages use where the prelude has a different one.
pub const METHODS: &[Alias] = &[
    alias("length", "len"),
    alias("size", "len"),
    alias("count", "len"),
    alias("append", "push"),
    alias("add", "push"),
    alias("push_back", "push"),
    alias("pop_back", "pop"),
    alias("toUpperCase", "upper"),
    alias("toUpper", "upper"),
    alias("to_upper", "upper"),
    alias("to_uppercase", "upper"),
    alias("uppercase", "upper"),
    alias("upcase", "upper"),
    alias("toLowerCase", "lower"),
    alias("toLower", "lower"),
    alias("to_lower", "lower"),
    alias("to_lowercase", "lower"),
    alias("lowercase", "lower"),
    alias("downcase", "lower"),
    alias("strip", "trim"),
    alias("startswith", "starts_with"),
    alias("startsWith", "starts_with"),
    alias("endswith", "ends_with"),
    alias("endsWith", "ends_with"),
    alias("includes", "contains"),
    alias("has", "contains"),
    alias("has_key", "contains"),
    alias("contains_key", "contains"),
    alias("indexOf", "index_of"),
    alias("index", "index_of"),
    alias("toString", "to_str"),
    alias("to_string", "to_str"),
    alias("parseInt", "to_int"),
    alias("parse_int", "to_int"),
    alias("parseFloat", "to_float"),
    alias("parse_float", "to_float"),
    alias("items", "entries"),
    alias("sort_by", "sorted_by"),
    alias("sort_by_key", "sorted_by"),
    alias("split_whitespace", "words"),
    alias("substring", "slice"),
    alias("substr", "slice"),
    alias("replaceAll", "replace"),
    alias("replace_all", "replace"),
    alias("get_or_default", "get_or"),
    alias("getOrDefault", "get_or"),
    alias("isEmpty", "is_empty"),
    alias("isSome", "is_some"),
    alias("isNone", "is_none"),
    alias("unwrapOr", "unwrap_or"),
];

/// Method names other languages use on one kind of value, where the prelude names
/// that kind's method differently: a map's `insert` is `set`, though a list's is
/// `insert`. The checker answers these where it knows the receiver's type, and the
/// runtime, which always knows the kind of the value it holds, where it does not.
pub const KIND_METHODS: &[(Receiver, Alias)] = &[
    (Receiver::Map, alias("insert", "set")),
    (Receiver::Map, alias("put", "set")),
    (Receiver::Map, alias("add", "set")),
    (Receiver::Map, alias("update", "set")),
    (Receiver::Map, alias("push", "set")),
    (Receiver::Map, alias("delete", "remove")),
    (Receiver::Map, alias("pop", "remove")),
    (Receiver::Map, alias("get_or_else", "get_or")),
    (Receiver::List, alias("delete", "remove")),
    (Receiver::List, alias("put", "set")),
    (Receiver::Str, alias("index_of", "find")),
    (Receiver::Str, alias("length", "len")),
];

/// Operation names other languages use on a prelude capability, where the prelude
/// names the operation differently: a file is read with `read`, whatever it is read as.
pub const OPERATIONS: &[(&str, Alias)] = &[
    ("Fs", alias("read_file", "read")),
    ("Fs", alias("readFile", "read")),
    ("Fs", alias("readFileSync", "read")),
    ("Fs", alias("read_text", "read")),
    ("Fs", alias("read_to_string", "read")),
    ("Fs", alias("read_string", "read")),
    ("Fs", alias("read_all", "read")),
    ("Fs", alias("open", "read")),
    ("Fs", alias("load", "read")),
    ("Fs", alias("write_file", "write")),
    ("Fs", alias("writeFile", "write")),
    ("Fs", alias("writeFileSync", "write")),
    ("Fs", alias("write_text", "write")),
    ("Fs", alias("write_string", "write")),
    ("Fs", alias("write_all", "write")),
    ("Fs", alias("save", "write")),
    ("Fs", alias("list_dir", "list")),
    ("Fs", alias("listdir", "list")),
    ("Fs", alias("read_dir", "list")),
    ("Fs", alias("readdir", "list")),
    ("Fs", alias("readdirSync", "list")),
    ("Fs", alias("ls", "list")),
    ("Fs", alias("entries", "list")),
    ("Fs", alias("is_file", "exists")),
    ("Fs", alias("file_exists", "exists")),
    ("Fs", alias("existsSync", "exists")),
    ("Fs", alias("has", "exists")),
    ("Net", alias("fetch", "get")),
    ("Net", alias("request", "get")),
    ("Net", alias("http_get", "get")),
    ("Net", alias("get_json", "get")),
    ("Net", alias("get_text", "get")),
    ("Net", alias("send", "post")),
    ("Net", alias("http_post", "post")),
    ("Net", alias("post_json", "post")),
    ("Net", alias("post_text", "post")),
    ("Net", alias("http_put", "put")),
    ("Net", alias("put_json", "put")),
    ("Net", alias("http_patch", "patch")),
    ("Net", alias("patch_json", "patch")),
    ("Net", alias("http_delete", "delete")),
    ("Net", alias("del", "delete")),
    ("Net", alias("remove", "delete")),
    ("Model", alias("ask", "complete")),
    ("Model", alias("chat", "complete")),
    ("Model", alias("prompt", "complete")),
    ("Model", alias("generate", "complete")),
    ("Model", alias("completion", "complete")),
    ("Model", alias("create", "complete")),
    ("Model", alias("invoke", "complete")),
    ("Model", alias("call", "complete")),
    ("Model", alias("query", "complete")),
    ("Model", alias("run", "complete")),
    ("Model", alias("parse", "extract")),
    ("Model", alias("structured", "extract")),
    ("Model", alias("extract_json", "extract")),
    ("Model", alias("generate_object", "extract")),
];

/// The operation of the prelude capability `capability` that `name` meant, taking
/// `arity` arguments: another language's name for it, if the capability has that
/// operation at that arity.
#[must_use]
pub fn nearest_operation(capability: &str, name: &str, arity: usize) -> Option<&'static str> {
    let wyrd = OPERATIONS
        .iter()
        .find(|(on, alias)| *on == capability && alias.foreign == name)
        .map(|(_, alias)| alias.wyrd)?;
    prelude::capability(capability)?
        .operations
        .iter()
        .any(|op| op.name == wyrd && op.arity.contains(&arity))
        .then_some(wyrd)
}

/// The method of `kind` that `name` meant, taking `arity` arguments: another language's
/// name for it on that kind (a map's `insert` is `set`), on any kind (`length` is
/// `len`), or a close spelling of one of that kind's methods. The checker asks this of
/// a receiver whose type it knows, and the runtime of a value it holds, so both name
/// the same repair.
#[must_use]
pub fn nearest_method(kind: Receiver, name: &str, arity: usize) -> Option<&'static str> {
    let of_kind = |m: &&prelude::Method| {
        (m.receiver == kind || m.receiver == Receiver::Any) && m.arity.contains(&arity)
    };
    let has = |wanted: &str| {
        prelude::METHODS
            .iter()
            .filter(of_kind)
            .any(|m| m.name == wanted)
    };
    let named = KIND_METHODS
        .iter()
        .find(|(on, alias)| *on == kind && alias.foreign == name)
        .map(|(_, alias)| alias.wyrd)
        .or_else(|| lookup(METHODS, name));
    if let Some(wyrd) = named.filter(|wyrd| has(wyrd)) {
        return Some(wyrd);
    }
    crate::closest(
        name,
        prelude::METHODS.iter().filter(of_kind).map(|m| m.name),
    )
}

/// The names other languages give a fold over a list — one value built up from every
/// item — which Wyrd writes as a `var` and a `for`; the checker rewrites the call.
pub const FOLDS: &[&str] = &[
    "fold",
    "reduce",
    "foldl",
    "fold_left",
    "foldLeft",
    "inject",
    "aggregate",
];

/// A free function another language calls where Wyrd has a method on the first
/// argument that takes arguments of its own: `tail(xs)` is `xs.skip(1)`. The foreign
/// name, the method, and the method's arguments as written.
pub const FUNCTIONS_AS_CALLS: &[(&str, &str, &str)] = &[
    ("tail", "skip", "1"),
    ("rest", "skip", "1"),
    ("cdr", "skip", "1"),
];

/// A prelude method given more arguments than it takes, the way another language's
/// method of that name takes them, and the Wyrd method that does: Python's
/// `d.get(key, default)` is `get_or`. The name, the count given, and the method.
pub const ARITIES: &[(&str, usize, &str)] = &[("get", 2, "get_or")];

/// The method meant by `name` given `argc` arguments, where `name` is a prelude method
/// that does not take that many.
#[must_use]
pub fn by_arity(name: &str, argc: usize) -> Option<&'static str> {
    ARITIES
        .iter()
        .find(|(foreign, count, _)| *foreign == name && *count == argc)
        .map(|(_, _, wyrd)| *wyrd)
}

/// The method that gives back a changed copy where `method` changes its receiver in
/// place: `sort` and `sorted`.
#[must_use]
pub fn copying(method: &str) -> Option<&'static str> {
    match method {
        "sort" => Some("sorted"),
        "reverse" => Some("reversed"),
        _ => None,
    }
}

/// The Wyrd spelling of `foreign` in `table`, if it has one.
#[must_use]
pub fn lookup(table: &[Alias], foreign: &str) -> Option<&'static str> {
    table.iter().find(|a| a.foreign == foreign).map(|a| a.wyrd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_alias_names_an_operation_of_its_capability() {
        for (capability, row) in OPERATIONS {
            let declared = prelude::capability(capability)
                .unwrap_or_else(|| panic!("`{capability}` is a prelude capability"));
            assert!(
                declared.operations.iter().any(|op| op.name == row.wyrd),
                "`{capability}` has no operation `{}` (for `{}`)",
                row.wyrd,
                row.foreign
            );
            assert!(
                !declared.operations.iter().any(|op| op.name == row.foreign),
                "`{}` is already an operation of `{capability}`",
                row.foreign
            );
        }
        // The name is answered only at an arity the operation takes.
        assert_eq!(nearest_operation("Fs", "read_file", 1), Some("read"));
        assert_eq!(nearest_operation("Fs", "read_file", 3), None);
        assert_eq!(nearest_operation("Net", "read_file", 1), None);
    }

    #[test]
    fn every_method_alias_names_a_prelude_method() {
        for row in METHODS.iter().chain(FUNCTIONS_AS_METHODS) {
            assert!(
                prelude::is_method(row.wyrd),
                "`{}` is not a method",
                row.wyrd
            );
            assert!(
                !prelude::is_method(row.foreign),
                "`{}` is real",
                row.foreign
            );
        }
    }

    #[test]
    fn every_call_and_arity_habit_names_a_method_at_an_arity_it_takes() {
        let takes = |name: &str, argc: usize| {
            prelude::METHODS
                .iter()
                .any(|m| m.name == name && m.arity.contains(&argc))
        };
        for (foreign, method, args) in FUNCTIONS_AS_CALLS {
            assert!(takes(method, args.split(',').count()), "`{method}({args})`");
            assert!(!prelude::is_method(foreign), "`{foreign}` is real");
            assert!(prelude::function(foreign).is_none(), "`{foreign}` is real");
        }
        for (foreign, count, method) in ARITIES {
            assert!(prelude::is_method(foreign), "`{foreign}` is a method");
            assert!(!takes(foreign, *count), "`{foreign}` takes {count} already");
            assert!(takes(method, *count), "`{method}` takes {count}");
        }
        assert_eq!(by_arity("get", 2), Some("get_or"));
        assert_eq!(by_arity("get", 1), None);
    }

    #[test]
    fn every_name_alias_names_something_that_exists() {
        for row in NAMES {
            let exists = prelude::operation(row.wyrd).is_some()
                || prelude::function(row.wyrd).is_some()
                || matches!(row.wyrd, "None" | "true" | "false");
            assert!(exists, "`{}` -> `{}` names nothing", row.foreign, row.wyrd);
        }
    }

    #[test]
    fn every_kind_alias_renames_to_a_method_of_that_kind_from_one_it_lacks() {
        let has = |kind: Receiver, name: &str| {
            prelude::METHODS
                .iter()
                .any(|m| m.name == name && (m.receiver == kind || m.receiver == Receiver::Any))
        };
        for (kind, alias) in KIND_METHODS {
            assert!(has(*kind, alias.wyrd), "{kind:?} has no `{}`", alias.wyrd);
            assert!(
                !has(*kind, alias.foreign),
                "{kind:?} has `{}`",
                alias.foreign
            );
        }
    }

    #[test]
    fn a_foreign_name_appears_once_per_table() {
        for table in [NAMES, FUNCTIONS_AS_METHODS, METHODS] {
            for (i, a) in table.iter().enumerate() {
                assert!(
                    table[i + 1..].iter().all(|b| b.foreign != a.foreign),
                    "`{}` twice",
                    a.foreign
                );
            }
        }
    }
}

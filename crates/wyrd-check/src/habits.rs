//! Names other languages use for things Wyrd has, as data.
//!
//! A model writing Wyrd brings the habits of the languages it learned first: `print(…)`,
//! `null`, `xs.length()`, `len(xs)`, `json.loads(…)`. Each row maps one such name to
//! the Wyrd one, so the checker answers the habit with an exact repair rather than a
//! bare "not defined" (§6.3). The rows are literal on purpose; a near-miss spelling is
//! found by edit distance instead (see `names`).

use crate::prelude::Receiver;

/// A name another language uses, and the Wyrd name for the same thing.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Alias {
    pub foreign: &'static str,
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
];

/// Functions other languages call where Wyrd has a method on the first argument:
/// `str(n)` is `n.to_str()`. A free call whose name *is* a prelude method (`len(xs)`)
/// is rewritten the same way without needing a row.
pub const FUNCTIONS_AS_METHODS: &[Alias] = &[
    alias("str", "to_str"),
    alias("String", "to_str"),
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
/// `insert`. The runtime knows the kind, so it can answer these where the checker,
/// without types, cannot.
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

/// The Wyrd spelling of `foreign` in `table`, if it has one.
#[must_use]
pub fn lookup(table: &[Alias], foreign: &str) -> Option<&'static str> {
    table.iter().find(|a| a.foreign == foreign).map(|a| a.wyrd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude;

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

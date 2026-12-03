//! Standard modules (ADR-0041): what a `use` of one brings into scope, and the calls of
//! what it brings.
//!
//! There is no module system yet. A `use` says where an outside name comes from, and
//! the checker takes its word. One module is the toolchain's own, `std.labels`, and
//! what it provides is data ([`prelude::STD`]): `use std.labels.{declassify}` brings
//! `declassify` into scope, and nothing else does, so a program that does not import it
//! is checked and run exactly as it was before the module existed.
//!
//! A standard function is **surface syntax** (§8.1), not a new kind of call.
//! [`elaborate`] rewrites `declassify(value, to: {internal}, using: d, reason: "…")`
//! into the operation it stands for, `d.declassify(value, {internal}, "…")`, on the
//! capability the call names. That is what runs, and what `wyrd elaborate` prints, so
//! the broker decides a declassification as it decides every other operation (§9.4).
//!
//! The call is held to its form here, where a repair can write what is missing
//! (`W8002`): the value first, then `to:`, `using:`, and `reason:` by name, each once,
//! and `to:` written as a set of labels.

use std::collections::{BTreeMap, BTreeSet};

use wyrd_syntax::ast::{Arg, Expr, FnBody, FnSig, Ident, Item, Lit, Module};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::collect::type_name;
use crate::grants::bound_names;
use crate::prelude::{self, StdFunction};

/// The standard functions a module imports, by the name each goes by there.
#[derive(Clone, Debug, Default)]
pub struct Imports {
    by_name: BTreeMap<String, &'static StdFunction>,
}

impl Imports {
    /// What `module`'s `use` lines import from the standard modules. A name the module
    /// also defines means the module's own definition, as it does for a prelude name.
    #[must_use]
    pub fn of(module: &Module) -> Imports {
        let defined: Vec<&str> = module.items.iter().filter_map(Item::name).collect();
        let mut by_name = BTreeMap::new();
        for (from, name) in imported(module) {
            if defined.contains(&name.text.as_str()) {
                continue;
            }
            if let Some(function) = prelude::std_function(&from, &name.text) {
                by_name.insert(name.text.clone(), function);
            }
        }
        Imports { by_name }
    }

    /// The standard function `name` means here, if it is one the module imports.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&'static StdFunction> {
        self.by_name.get(name).copied()
    }

    /// Whether the module imports no standard function.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// Each name `module` imports, with the module it comes from: `use a.b.{c, d}` imports
/// `c` and `d` from `a.b`, and `use a.b.c` imports `c` from `a.b`.
fn imported(module: &Module) -> Vec<(String, &Ident)> {
    let dotted = |segments: &[Ident]| {
        let names: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        names.join(".")
    };
    let mut found = Vec::new();
    for item in &module.items {
        let Item::Use { path, group, .. } = item else {
            continue;
        };
        if group.is_empty() {
            if let Some((name, from)) = path.segments.split_last() {
                found.push((dotted(from), name));
            }
        } else {
            let from = dotted(&path.segments);
            found.extend(group.iter().map(|name| (from.clone(), name)));
        }
    }
    found
}

/// Report each name a `use` takes from a standard module that the module does not have
/// (`W0209`), with the nearest one it does have as the repair. A module the toolchain
/// does not know is taken on trust, as every import was before one was known.
pub(crate) fn check_imports(module: &Module, diagnostics: &mut Vec<Diagnostic>) {
    for (from, name) in imported(module) {
        let members = prelude::std_members(&from);
        if members.is_empty() || members.contains(&name.text.as_str()) {
            continue;
        }
        let listed: Vec<String> = members.iter().map(|m| format!("`{m}`")).collect();
        let diagnostic = Diagnostic::error(
            codes::UNKNOWN_MEMBER,
            format!(
                "`{from}` has no member `{}`; it has {}",
                name.text,
                listed.join(", ")
            ),
            name.span,
        );
        diagnostics.push(match crate::closest(&name.text, members.iter().copied()) {
            Some(near) => diagnostic.with_repair(
                format!("replace `{}` with `{near}`", name.text),
                name.span,
                near,
            ),
            None => diagnostic,
        });
    }
}

/// Whether `module` imports a standard function, and so needs elaborating to run.
#[must_use]
pub fn uses_std(module: &Module) -> bool {
    !Imports::of(module).is_empty()
}

/// Rewrite every call of a standard function in `module` into the capability operation
/// it stands for, and report each call that is not written as one is (`W8002`). Such a
/// call is left as it is: the report is what stops the program.
#[must_use]
pub fn elaborate(module: &Module) -> (Module, Vec<Diagnostic>) {
    let imports = Imports::of(module);
    let mut diagnostics = Vec::new();
    let mut elaborated = module.clone();
    if imports.is_empty() {
        return (elaborated, diagnostics);
    }
    for item in &mut elaborated.items {
        if let Item::Fn {
            sig,
            body: FnBody::Block { block },
            ..
        } = item
        {
            let mut pass = Elaboration {
                imports: &imports,
                bound: bound_names(sig, block),
                sig,
                diagnostics: &mut diagnostics,
            };
            block.for_each_expr_mut(&mut |expr| pass.expr(expr));
        }
    }
    (elaborated, diagnostics)
}

struct Elaboration<'s> {
    imports: &'s Imports,
    /// Every name the function binds itself. A call to one of them is a call to the
    /// local, not to the import of that name, and is left alone.
    bound: BTreeSet<String>,
    /// The function the calls are in: a repair names the capability it holds.
    sig: &'s FnSig,
    diagnostics: &'s mut Vec<Diagnostic>,
}

impl Elaboration<'_> {
    fn expr(&mut self, expr: &mut Expr) {
        expr.for_each_child_mut(&mut |child| self.expr(child));
        let Expr::Call {
            callee, args, span, ..
        } = expr
        else {
            return;
        };
        let Expr::Name { ident, .. } = callee.as_ref() else {
            return;
        };
        if self.bound.contains(&ident.text) {
            return;
        }
        let Some(function) = self.imports.get(&ident.text) else {
            return;
        };
        if let Some(diagnostic) = malformed(function, args, *span, self.sig) {
            self.diagnostics.push(diagnostic);
            return;
        }
        let (at, span) = (ident.span, *span);
        *expr = operation(function, std::mem::take(args), at, span);
    }
}

/// The operation a call written as it should be stands for: `using.operation(value, …)`,
/// with the other named arguments in the order the function lists them. `at` is where
/// the function was named, which is where the operation is taken to be written.
fn operation(function: &StdFunction, args: Vec<Arg>, at: Span, span: Span) -> Expr {
    let plain = |value: Expr| Arg {
        name: None,
        span: value.span(),
        value,
    };
    let mut given = Vec::new();
    let mut receiver = None;
    let mut named: BTreeMap<String, Expr> = BTreeMap::new();
    for arg in args {
        match arg.name {
            None => given.push(plain(arg.value)),
            Some(name) if name.text == function.receiver => receiver = Some(arg.value),
            Some(name) => {
                named.insert(name.text, arg.value);
            }
        }
    }
    for name in function.named {
        if let Some(value) = named.remove(*name) {
            given.push(plain(value));
        }
    }
    Expr::Call {
        callee: Box::new(Expr::Field {
            base: Box::new(receiver.unwrap_or(Expr::Error { span: at })),
            field: Ident {
                text: function.operation.to_string(),
                span: at,
            },
            span: at,
        }),
        args: given,
        span,
    }
}

/// A report of a call that is not written as one is.
fn error(message: String, at: Span) -> Diagnostic {
    Diagnostic::error(codes::DECLASSIFY_MALFORMED, message, at)
}

/// What is wrong with how a call of `function` is written, if anything is: the first
/// thing, with the edit that writes it right. One edit a round, as every repair is.
fn malformed(function: &StdFunction, args: &[Arg], span: Span, sig: &FnSig) -> Option<Diagnostic> {
    let holder = holder(function, sig);
    // The call ends with its closing parenthesis: what is added goes just before it.
    let close = span.end.saturating_sub(1) as usize;
    let first = match value_given(function, args, span, close, &holder) {
        Ok(first) => first,
        Err(diagnostic) => return Some(diagnostic),
    };
    let seen = match placed(function, args) {
        Ok(seen) => seen,
        Err(diagnostic) => return Some(diagnostic),
    };
    if let Some(wanted) = function.named.iter().find(|name| !seen.contains(*name)) {
        // In the order the call is written: `to` after the value, the rest at the end.
        let at = if *wanted == "to" {
            first.span.end as usize
        } else {
            close
        };
        return Some(missing(function, wanted, &holder, span, at));
    }
    not_a_set(function, args, span)
}

/// The value a call is given first, with no name; or the report of a call given none.
fn value_given<'a>(
    function: &StdFunction,
    args: &'a [Arg],
    span: Span,
    close: usize,
    holder: &str,
) -> Result<&'a Arg, Diagnostic> {
    let name = function.name;
    let Some(first) = args.first() else {
        let whole = format!("???, to: {{}}, using: {holder}, reason: ???");
        let diagnostic = error(
            format!(
                "`{name}` is given nothing: it is written `{}`",
                function.written
            ),
            span,
        );
        return Err(diagnostic.with_repair(
            format!(
                "write its parts, with a hole for each that is yours to say: `{name}({whole})`"
            ),
            Span::new(close, close),
            whole,
        ));
    };
    let Some(label) = &first.name else {
        return Ok(first);
    };
    let at = first.span.start as usize;
    let diagnostic = error(
        format!(
            "`{name}` takes the value first, with no name: `{}`",
            function.written
        ),
        label.span,
    );
    Err(diagnostic.with_repair(
        "say which value: a hole stands for it until it is written",
        Span::new(at, at),
        "???, ",
    ))
}

/// The names the arguments after the value are given by, each once and each one the
/// function takes; or the report of the first that is not: one with no name, one the
/// function does not take, or one given twice.
fn placed(function: &StdFunction, args: &[Arg]) -> Result<Vec<&'static str>, Diagnostic> {
    let name = function.name;
    let is_given = |wanted: &str| {
        args.iter()
            .any(|arg| arg.name.as_ref().is_some_and(|n| n.text == wanted))
    };
    let mut seen: Vec<&'static str> = Vec::new();
    for (i, arg) in args.iter().enumerate().skip(1) {
        // The argument and the comma before it, for an edit that takes it out.
        let whole = Span::new(args[i - 1].span.end as usize, arg.span.end as usize);
        let Some(label) = &arg.name else {
            let message = format!(
                "after the value, `{name}`'s arguments are named: `{}`",
                function.written
            );
            let meant = function.named.get(i - 1).filter(|n| !is_given(n));
            let at = arg.span.start as usize;
            return Err(match meant {
                Some(meant) => error(message, arg.span).with_repair(
                    format!("name it: `{meant}: {}`", format_expression(&arg.value, 0)),
                    Span::new(at, at),
                    format!("{meant}: "),
                ),
                None => error(message, arg.span).with_repair(
                    "take it out: nothing it could be is left to give",
                    whole,
                    "",
                ),
            });
        };
        let Some(known) = function.named.iter().find(|n| **n == label.text) else {
            let listed: Vec<String> = function.named.iter().map(|n| format!("`{n}:`")).collect();
            let message = format!(
                "`{name}` takes no `{}:`; after the value it takes {}",
                label.text,
                listed.join(", ")
            );
            let left = function.named.iter().copied().filter(|n| !is_given(n));
            return Err(match crate::closest(&label.text, left) {
                Some(near) => error(message, label.span).with_repair(
                    format!("replace `{}` with `{near}`", label.text),
                    label.span,
                    near,
                ),
                None => error(message, label.span).with_repair("take it out", whole, ""),
            });
        };
        if seen.contains(known) {
            return Err(
                error(format!("`{known}:` is given twice"), label.span).with_repair(
                    "take the second out",
                    whole,
                    "",
                ),
            );
        }
        seen.push(known);
    }
    Ok(seen)
}

/// The report of a call that leaves `wanted` out, with the edit that adds it at `at`:
/// the capability the function holds, no label at all, or a hole for what only the
/// author can say.
fn missing(
    function: &StdFunction,
    wanted: &str,
    holder: &str,
    span: Span,
    at: usize,
) -> Diagnostic {
    let (message, description, text) = if wanted == function.receiver {
        (
            format!(
                "a declassification names the `{}` that allows it: `{wanted}: {holder}`",
                function.capability
            ),
            format!("add `{wanted}: {holder}`"),
            format!("{wanted}: {holder}"),
        )
    } else if wanted == "to" {
        (
            "a declassification says which labels the result still carries: `to: \
             {internal}`, or `to: {}` for none"
                .to_string(),
            "add `to: {}`: the result carries no label".to_string(),
            "to: {}".to_string(),
        )
    } else {
        (
            format!(
                "a declassification states its {wanted}, which is written down with it: \
                 `{wanted}: \"…\"`"
            ),
            format!("add `{wanted}: ???`: a hole until it is written"),
            format!("{wanted}: ???"),
        )
    };
    error(message, span).with_repair(description, Span::new(at, at), format!(", {text}"))
}

/// The report of a `to:` that is not written as a set of labels, if it is not. Labels
/// written as data become the set; labels worked out as the program runs go to the
/// operation, which takes a list.
fn not_a_set(function: &StdFunction, args: &[Arg], span: Span) -> Option<Diagnostic> {
    let to = args
        .iter()
        .find(|arg| arg.name.as_ref().is_some_and(|n| n.text == "to"))?;
    if matches!(to.value, Expr::Labels { .. }) {
        return None;
    }
    let message = "`to:` takes the labels the result keeps written as a set: `{internal}`";
    if let Some(labels) = literal_labels(&to.value) {
        let set = format!("{{{}}}", labels.join(", "));
        return Some(error(message.to_string(), to.value.span()).with_repair(
            format!("write them as a set: `{set}`"),
            to.value.span(),
            set,
        ));
    }
    let call = format_expression(&operation(function, args.to_vec(), span, span), 0);
    let diagnostic = error(
        format!(
            "{message}; labels computed as the program runs go to the operation, which takes \
             a list"
        ),
        to.value.span(),
    );
    Some(diagnostic.with_repair(format!("call the operation: `{call}`"), span, call))
}

/// The labels a list of text literals, or one text literal, names: what `to:` was given
/// by someone writing the labels as data. `None` for anything else, or for text that is
/// not a label's name.
fn literal_labels(value: &Expr) -> Option<Vec<String>> {
    let name = |expr: &Expr| match expr {
        Expr::Lit {
            value: Lit::Str { value },
            ..
        } if is_label(value) => Some(value.clone()),
        _ => None,
    };
    match value {
        Expr::List { elems, .. } => elems.iter().map(name).collect(),
        other => name(other).map(|label| vec![label]),
    }
}

/// Whether `text` can be a label: a name, as `--label` and a field's `@ {…}` take one.
fn is_label(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The name a repair writes for the capability `function` is given: the function's
/// parameter of that type, if it has one, or else the name a parameter holding it goes
/// by, which the repair for a missing capability then adds.
fn holder(function: &StdFunction, sig: &FnSig) -> String {
    let held = sig.params.iter().find(|param| {
        param
            .ty
            .as_ref()
            .is_some_and(|ty| type_name(ty) == function.capability)
    });
    match held {
        Some(param) => param.name.text.clone(),
        None => prelude::capability(function.capability)
            .map_or(function.receiver, |capability| capability.holder)
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_syntax::format::format_module;
    use wyrd_syntax::parse;

    const HEAD: &str = "module m\n\nuse std.labels.{declassify}\n\n";

    fn module(body: &str) -> Module {
        let parsed = parse(&format!("{HEAD}{body}"));
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        parsed.module
    }

    /// The source with each call's repair applied until none is left, and how many
    /// rounds that took.
    fn repaired(body: &str) -> (String, usize) {
        let mut source = format!("{HEAD}{body}");
        for round in 0..8 {
            let parsed = parse(&source);
            assert!(!parsed.has_errors(), "{source}\n{:#?}", parsed.diagnostics);
            let (_, diagnostics) = elaborate(&parsed.module);
            let Some(diagnostic) = diagnostics.first() else {
                return (source, round);
            };
            assert_eq!(diagnostic.code, codes::DECLASSIFY_MALFORMED);
            let repair = diagnostic.repair.as_ref().expect("every one has a repair");
            source.replace_range(
                repair.span.start as usize..repair.span.end as usize,
                &repair.replacement,
            );
        }
        panic!("the repairs did not converge: {source}");
    }

    #[test]
    fn a_declassification_elaborates_to_the_operation_of_the_capability_it_names() {
        let written = module(
            "fn f(x: Str, d: Declassify) -> Str uses { declassify } {\n    \
             declassify(x, reason: \"aggregate, k>=50\", to: {internal}, using: d)\n}\n",
        );
        let (elaborated, diagnostics) = elaborate(&written);
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
        let text = format_module(&elaborated);
        assert!(
            text.contains("d.declassify(x, {internal}, \"aggregate, k>=50\")"),
            "{text}"
        );
        assert!(!text.contains("using:"), "{text}");
    }

    #[test]
    fn a_name_the_function_binds_or_the_module_defines_is_not_the_import() {
        let shadowed = module(
            "fn f(x: Str, declassify: Str) -> Str {\n    declassify(x, to: {}, using: x, reason: x)\n}\n",
        );
        let (elaborated, diagnostics) = elaborate(&shadowed);
        assert!(diagnostics.is_empty());
        assert_eq!(format_module(&elaborated), format_module(&shadowed));
        let own =
            module("fn declassify(x: Str) -> Str { x }\n\nfn f(x: Str) -> Str { declassify(x) }\n");
        assert!(Imports::of(&own).is_empty());
        assert!(!uses_std(&own));
    }

    #[test]
    fn a_module_that_imports_nothing_is_left_as_it_is() {
        let parsed = parse("module m\n\nfn f(x: Str) -> Str { declassify(x, to: {}) }\n");
        let (elaborated, diagnostics) = elaborate(&parsed.module);
        assert!(diagnostics.is_empty());
        assert_eq!(elaborated, parsed.module);
    }

    #[test]
    fn every_way_of_writing_it_wrong_is_repaired_to_the_form() {
        let held = |call: &str| {
            format!("fn f(x: Str, d: Declassify) -> Str uses {{ declassify }} {{\n    {call}\n}}\n")
        };
        for (call, written, rounds) in [
            // Nothing: every part, with a hole for each that only the author can say.
            (
                "declassify()",
                "declassify(???, to: {}, using: d, reason: ???)",
                1,
            ),
            // No value.
            (
                "declassify(to: {}, using: d, reason: \"r\")",
                "declassify(???, to: {}, using: d, reason: \"r\")",
                1,
            ),
            // By position: each is named for its place.
            (
                "declassify(x, {internal}, d, \"r\")",
                "declassify(x, to: {internal}, using: d, reason: \"r\")",
                3,
            ),
            // What is missing is added: the reason as a hole.
            (
                "declassify(x)",
                "declassify(x, to: {}, using: d, reason: ???)",
                3,
            ),
            (
                "declassify(x, to: {pii}, using: d)",
                "declassify(x, to: {pii}, using: d, reason: ???)",
                1,
            ),
            // A near name, a far one, and one given twice.
            (
                "declassify(x, to: {}, usin: d, reason: \"r\")",
                "declassify(x, to: {}, using: d, reason: \"r\")",
                1,
            ),
            (
                "declassify(x, to: {}, using: d, reason: \"r\", because: \"q\")",
                "declassify(x, to: {}, using: d, reason: \"r\")",
                1,
            ),
            (
                "declassify(x, to: {}, using: d, reason: \"r\", to: {pii})",
                "declassify(x, to: {}, using: d, reason: \"r\")",
                1,
            ),
            // Labels written as data become a set.
            (
                "declassify(x, to: [\"internal\", \"pii\"], using: d, reason: \"r\")",
                "declassify(x, to: {internal, pii}, using: d, reason: \"r\")",
                1,
            ),
            (
                "declassify(x, to: \"internal\", using: d, reason: \"r\")",
                "declassify(x, to: {internal}, using: d, reason: \"r\")",
                1,
            ),
            // Labels worked out as the program runs go to the operation.
            (
                "declassify(x, to: x.split(\",\"), using: d, reason: \"r\")",
                "d.declassify(x, x.split(\",\"), \"r\")",
                1,
            ),
        ] {
            let (source, took) = repaired(&held(call));
            assert!(source.contains(written), "{call}:\n{source}");
            assert_eq!(took, rounds, "{call}");
        }
        // With no `Declassify` to name, the repair names the parameter that would hold
        // one, which the repair for a missing capability then adds.
        let (source, _) =
            repaired("fn f(x: Str) -> Str {\n    declassify(x, to: {}, reason: \"r\")\n}\n");
        assert!(
            source.contains("declassify(x, to: {}, reason: \"r\", using: declassifier)"),
            "{source}"
        );
    }

    #[test]
    fn a_standard_module_has_only_what_it_provides() {
        let parsed =
            parse("module m\n\nuse std.labels.{declasify, declassify}\nuse std.net.{Net}\n");
        let mut diagnostics = Vec::new();
        check_imports(&parsed.module, &mut diagnostics);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
        assert_eq!(diagnostics[0].code, codes::UNKNOWN_MEMBER);
        assert!(diagnostics[0]
            .message
            .contains("`std.labels` has no member `declasify`"));
        assert_eq!(
            diagnostics[0].repair.as_ref().unwrap().replacement,
            "declassify"
        );
        // The form without braces names the module and the member in one path.
        let parsed = parse("module m\n\nuse std.labels.declassify\n");
        assert!(Imports::of(&parsed.module).get("declassify").is_some());
    }

    #[test]
    fn every_standard_function_is_an_operation_of_a_prelude_capability() {
        for function in prelude::STD {
            let capability = prelude::capability(function.capability).unwrap_or_else(|| {
                panic!("{}: no capability `{}`", function.name, function.capability)
            });
            let operation = capability
                .operations
                .iter()
                .find(|op| op.name == function.operation)
                .unwrap_or_else(|| {
                    panic!("{}: no operation `{}`", function.name, function.operation)
                });
            assert!(
                function.named.contains(&function.receiver),
                "{}",
                function.name
            );
            // The value, and every named argument but the capability itself.
            assert_eq!(
                operation.arity,
                &[function.named.len()],
                "{}",
                function.name
            );
        }
    }
}

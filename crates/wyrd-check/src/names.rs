//! Name resolution inside bodies: every name a body uses has to mean something (§6.3).
//!
//! Undefined names, unknown members of a namespace (`json.loads`), and misnamed methods
//! are the commonest mistakes in code written by a model trained on other languages,
//! and the runtime would report each one only on reaching it, one run at a time.
//! Resolved statically, each becomes a diagnostic whose repair is usually a rename: to
//! the Wyrd spelling of another language's name ([`crate::habits`]), or to a close
//! spelling of something in scope.
//!
//! What is decided here, and what is left to the runtime:
//!
//! - **Names** are fully decidable. A name is a local, a module item, a name a `use`
//!   imports, a built-in (`Ok`, `None`, `range`, …), or a prelude namespace (`json`,
//!   `io`). Anything else is `W0207`. When nothing it could have meant is found, the
//!   repair makes it exist: a call to an unknown function declares a hole to implement
//!   (§6.6), an unknown value becomes a parameter of the function using it, and an
//!   assignment to an unknown name declares it with `var`.
//! - **Members of a namespace** — a prelude namespace, an effect, or a declared enum —
//!   are decidable too (`W0209`); the repair names the member meant, or the closest.
//! - **Methods** depend on the receiver's type, which is unknown without a type
//!   checker, and a value from outside the module may have methods this module cannot
//!   see. So an unknown method is rejected (`W0208`) only when the method meant can be
//!   named: another language's name for a prelude method (`length` for `len`), or a
//!   close misspelling of one. Any other unknown method is left to the runtime.

use std::collections::{BTreeMap, BTreeSet};

use wyrd_syntax::ast::{
    Arg, AssignOp, Block, Expr, FnBody, FnSig, Ident, Item, Module, Pattern, Stmt, Type,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::body::is_binding_name;
use crate::collect::{dotted_path, snake_case};
use crate::obligations::{Class, Held};
use crate::{habits, prelude};

/// Names every program can use without defining them.
const BUILTINS: &[&str] = &["Ok", "Err", "Some", "None", "resume"];

/// Resolve every name in every function body of `module`.
pub(crate) fn check_names(
    module: &Module,
    diagnostics: &mut Vec<Diagnostic>,
    held: &mut Vec<Held>,
) {
    let scope = ModuleScope::of(module);
    for item in &module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        let mut walker = Walker {
            module: &scope,
            sig,
            scopes: vec![sig.params.iter().map(|p| p.name.text.as_str()).collect()],
            diagnostics: &mut *diagnostics,
            held: &mut *held,
        };
        for contract in &sig.requires {
            walker.expr(contract);
        }
        // A postcondition talks about the value the function returns as `result`.
        walker.scopes.push(vec!["result"]);
        for contract in &sig.ensures {
            walker.expr(contract);
        }
        walker.scopes.pop();
        if let FnBody::Block { block } = body {
            walker.block(block);
        }
    }
}

/// What the module defines, for resolution.
struct ModuleScope<'m> {
    /// Every name a module item or a `use` brings into scope.
    defined: BTreeSet<&'m str>,
    /// Names that can be called: module functions and imports.
    callable: BTreeSet<&'m str>,
    /// How many arguments each module function takes.
    takes: BTreeMap<&'m str, usize>,
    structs: BTreeSet<&'m str>,
    /// Each enum's variants.
    enums: BTreeMap<&'m str, Vec<&'m str>>,
    /// Methods a declaration in the module provides: trait methods and capability
    /// operations.
    declared_methods: BTreeSet<&'m str>,
    /// The capabilities the module declares.
    capabilities: BTreeSet<&'m str>,
    /// Where a declaration added by a repair goes: the end of the module.
    end: usize,
    /// Where a `use` added by a repair goes: after the last one, or after the module's
    /// name where there is none. Whether there is one says how it is spaced.
    use_at: (usize, bool),
}

impl<'m> ModuleScope<'m> {
    fn of(module: &'m Module) -> Self {
        let mut scope = ModuleScope {
            defined: BTreeSet::new(),
            callable: BTreeSet::new(),
            takes: BTreeMap::new(),
            structs: BTreeSet::new(),
            enums: BTreeMap::new(),
            declared_methods: BTreeSet::new(),
            capabilities: BTreeSet::new(),
            end: module.span.end as usize,
            use_at: (module.name.span.end as usize, false),
        };
        for item in &module.items {
            match item {
                Item::Use {
                    path, group, span, ..
                } => {
                    scope.use_at = (span.end as usize, true);
                    let imported: Vec<&str> = if group.is_empty() {
                        path.segments
                            .last()
                            .map(|s| s.text.as_str())
                            .into_iter()
                            .collect()
                    } else {
                        group.iter().map(|i| i.text.as_str()).collect()
                    };
                    scope.defined.extend(&imported);
                    scope.callable.extend(&imported);
                }
                Item::Fn { sig, .. } => {
                    scope.defined.insert(&sig.name.text);
                    scope.callable.insert(&sig.name.text);
                    scope
                        .takes
                        .entry(&sig.name.text)
                        .or_insert(sig.params.len());
                }
                Item::Struct { name, .. } => {
                    scope.defined.insert(&name.text);
                    scope.structs.insert(&name.text);
                }
                Item::Enum { name, variants, .. } => {
                    scope.defined.insert(&name.text);
                    let names = variants.iter().map(|v| v.name.text.as_str()).collect();
                    scope.enums.entry(&name.text).or_insert(names);
                }
                Item::Trait { name, methods, .. } => {
                    scope.defined.insert(&name.text);
                    scope
                        .declared_methods
                        .extend(methods.iter().map(|m| m.name.text.as_str()));
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    scope.defined.insert(&name.text);
                    scope.capabilities.insert(&name.text);
                    scope
                        .declared_methods
                        .extend(operations.iter().map(|m| m.name.text.as_str()));
                }
            }
        }
        // The prelude's capabilities are in scope everywhere, so their operations
        // are methods a value may have.
        for capability in prelude::CAPABILITIES {
            scope
                .declared_methods
                .extend(capability.operations.iter().map(|op| op.name));
        }
        scope
    }
}

/// The members of a prelude namespace — `json` has `parse`, `stringify`, `pretty` — or
/// an empty list when `root` is not one.
fn namespace_members(root: &str) -> Vec<&'static str> {
    let functions = prelude::FUNCTIONS.iter().map(|f| f.path);
    let operations = prelude::OPERATIONS.iter().map(|op| op.path);
    let mut members: Vec<&'static str> = functions
        .chain(operations)
        .filter_map(|path| path.strip_prefix(root)?.strip_prefix('.'))
        .collect();
    members.sort_unstable();
    members
}

/// Whether some prelude method called `name` accepts `argc` arguments.
fn method_accepts(name: &str, argc: usize) -> bool {
    prelude::METHODS
        .iter()
        .any(|m| m.name == name && m.arity.contains(&argc))
}

/// The leftmost name of a chain of field accesses, `a` in `a.b.c`.
fn root_ident(expr: &Expr) -> Option<&Ident> {
    match expr {
        Expr::Name { ident, .. } => Some(ident),
        Expr::Field { base, .. } => root_ident(base),
        _ => None,
    }
}

/// The edit distance between two names, ignoring case: insertions, deletions,
/// substitutions, and swaps of adjacent characters each cost one.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

/// The candidate closest to `name`, if one is close enough to be what was meant: within
/// a third of the name's length, at least one edit, and fewer edits than the name has
/// characters — every other one-letter name is one edit from `g`, and none of them is
/// what `g` meant. Ties go to the first candidate in sorted order, so the answer is
/// deterministic.
#[must_use]
pub fn closest<'c>(name: &str, candidates: impl IntoIterator<Item = &'c str>) -> Option<&'c str> {
    let length = name.chars().count();
    let limit = (length / 3).max(1).min(length.saturating_sub(1));
    let mut sorted: Vec<&str> = candidates.into_iter().filter(|c| *c != name).collect();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
        .into_iter()
        .map(|c| (distance(name, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// A repair: what it does, where, and the replacement text.
struct Fix {
    description: String,
    span: Span,
    replacement: String,
}

impl Fix {
    fn rename(from: &str, to: &str, span: Span) -> Self {
        Fix {
            description: format!("replace `{from}` with `{to}`"),
            span,
            replacement: to.to_string(),
        }
    }
}

struct Walker<'a, 'd> {
    module: &'d ModuleScope<'a>,
    sig: &'a FnSig,
    /// Lexical scopes, innermost last.
    scopes: Vec<Vec<&'a str>>,
    diagnostics: &'d mut Vec<Diagnostic>,
    /// What resolution leaves to the run (M25): a method no type has, with none near it.
    held: &'d mut Vec<Held>,
}

impl<'a> Walker<'a, '_> {
    fn bind(&mut self, name: &'a str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(name);
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().flatten().any(|bound| *bound == name)
    }

    fn locals(&self) -> Vec<&'a str> {
        self.scopes.iter().flatten().copied().collect()
    }

    /// Whether `name` means something here.
    fn resolves(&self, name: &str) -> bool {
        self.is_local(name)
            || self.module.defined.contains(name)
            || BUILTINS.contains(&name)
            || prelude::function(name).is_some()
            || !namespace_members(name).is_empty()
    }

    fn bind_pattern(&mut self, pattern: &'a Pattern) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => self.bind(&ident.text),
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    self.bind_pattern(arg);
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, block: &'a Block) {
        self.scopes.push(Vec::new());
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    self.expr(value);
                    self.bind(&name.text);
                }
                Stmt::Expr { expr, .. } => self.expr(expr),
                Stmt::Assign {
                    target,
                    op,
                    value,
                    span,
                } => {
                    self.expr(value);
                    self.assign_target(target, *op, *span);
                }
            }
        }
        if let Some(tail) = &block.tail {
            self.expr(tail);
        }
        self.scopes.pop();
    }

    fn expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name { ident, .. } => self.value_name(ident),
            Expr::Call { callee, args, span } => {
                self.call(callee, args, *span);
                for arg in args {
                    self.expr(&arg.value);
                }
            }
            Expr::Field { base, .. } => match root_ident(expr) {
                Some(root) => self.path(expr, root),
                None => self.expr(base),
            },
            Expr::Record { name, fields, .. } => {
                self.record_name(name);
                for field in fields {
                    self.expr(&field.value);
                }
            }
            Expr::Block { block, .. } => self.block(block),
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                self.expr(cond);
                self.block(then_block);
                if let Some(other) = else_branch {
                    self.expr(other);
                }
            }
            Expr::While { cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            Expr::As {
                principal, body, ..
            } => {
                self.expr(principal);
                self.block(body);
            }
            // A grant's names are parameters of the functions it fills; only its values
            // are resolved here.
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    self.expr(&grant.value);
                }
                self.block(body);
            }
            Expr::For {
                var, iter, body, ..
            } => {
                self.expr(iter);
                self.scopes.push(vec![var.text.as_str()]);
                self.block(body);
                self.scopes.pop();
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern);
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            Expr::Handle { body, arms, .. } => {
                self.expr(body);
                for arm in arms {
                    self.scopes
                        .push(arm.params.iter().map(|p| p.text.as_str()).collect());
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            Expr::Closure { params, body, .. } => {
                self.scopes
                    .push(params.iter().map(|p| p.name.text.as_str()).collect());
                self.block(body);
                self.scopes.pop();
            }
            other => other.for_each_child(&mut |child| self.expr(child)),
        }
    }

    // --- Names --------------------------------------------------------------------

    fn report(&mut self, code: &'static str, message: String, span: Span, fix: Fix) {
        self.diagnostics
            .push(Diagnostic::error(code, message, span).with_repair(
                fix.description,
                fix.span,
                fix.replacement,
            ));
    }

    fn value_name(&mut self, ident: &'a Ident) {
        if self.resolves(&ident.text) {
            return;
        }
        let fix = self.value_fix(&ident.text, ident.span);
        self.report(
            codes::UNDEFINED_NAME,
            format!("`{}` is not defined", ident.text),
            ident.span,
            fix,
        );
    }

    /// The fix for an unknown name used as a value: another language's name for a Wyrd
    /// one, a close spelling of a name in scope, or — failing both — a parameter, on
    /// the reading that the value was meant to come from the caller.
    fn value_fix(&self, name: &str, span: Span) -> Fix {
        if let Some(wyrd) = habits::lookup(habits::NAMES, name) {
            return Fix::rename(name, wyrd, span);
        }
        // A variant written unqualified, as after Rust's `use Risk::*`: qualify it when
        // exactly one enum has it.
        let owners: Vec<&str> = self
            .module
            .enums
            .iter()
            .filter(|(_, variants)| variants.contains(&name))
            .map(|(owner, _)| *owner)
            .collect();
        if let [owner] = owners.as_slice() {
            return Fix::rename(name, &format!("{owner}.{name}"), span);
        }
        let at = self.sig.params_close.start as usize;
        // `fs` / `net` with nothing in scope by that name: the capability, which
        // only a parameter can supply. There is no ambient filesystem or network
        // to reach for instead (§9.4). So too for a capability the module declares,
        // by its name in snake case: `issues` for `Issues`.
        let declared = self
            .module
            .capabilities
            .iter()
            .copied()
            .find(|c| snake_case(c) == name);
        let prelude = prelude::CAPABILITIES
            .iter()
            .find(|c| c.holder == name)
            .map(|c| c.name);
        if let Some(capability) = prelude.or(declared) {
            let param = format!("{name}: {capability}");
            return Fix {
                description: format!(
                    "authority arrives as a value: add `{param}` as a parameter of `{}`",
                    self.sig.name.text
                ),
                span: Span::new(at, at),
                replacement: if self.sig.params.is_empty() {
                    param
                } else {
                    format!(", {param}")
                },
            };
        }
        let mut candidates = self.locals();
        candidates.extend(self.module.defined.iter().copied());
        candidates.extend(BUILTINS);
        if let Some(near) = closest(name, candidates) {
            return Fix::rename(name, near, span);
        }
        Fix {
            description: format!(
                "if `{name}` should come from the caller, add it as a parameter of `{}`",
                self.sig.name.text
            ),
            span: Span::new(at, at),
            replacement: if self.sig.params.is_empty() {
                name.to_string()
            } else {
                format!(", {name}")
            },
        }
    }

    /// The name of a value of the declared capability `capability`: the function's
    /// parameter of that type if it has one, or else the capability's name in snake
    /// case, which [`Self::value_fix`] then makes a parameter of that type.
    fn value_of(&self, capability: &str) -> String {
        let declared = self.sig.params.iter().find(|p| {
            matches!(
                &p.ty,
                Some(Type::Named { path, args, .. })
                    if args.is_empty()
                        && matches!(path.segments.as_slice(), [only] if only.text == capability)
            )
        });
        match declared {
            Some(param) => param.name.text.clone(),
            None => snake_case(capability),
        }
    }

    /// `count = 0` with no `count` in scope. Where assignment also declares, as it does
    /// in several languages, this is a declaration, and the repair makes it one.
    fn assign_target(&mut self, target: &'a Expr, op: AssignOp, stmt: Span) {
        let Expr::Name { ident, .. } = target else {
            return self.expr(target);
        };
        if self.resolves(&ident.text) || op != AssignOp::Set {
            return self.expr(target);
        }
        let fix = match closest(&ident.text, self.locals()) {
            Some(near) => Fix::rename(&ident.text, near, ident.span),
            None => Fix {
                description: format!("declare it: `var {} = …`", ident.text),
                span: Span::new(stmt.start as usize, stmt.start as usize),
                replacement: "var ".to_string(),
            },
        };
        self.report(
            codes::UNDEFINED_NAME,
            format!("`{}` is not defined, so it cannot be assigned", ident.text),
            ident.span,
            fix,
        );
        // Reported once: later uses see the declaration the repair makes it.
        self.bind(&ident.text);
    }

    fn call(&mut self, callee: &'a Expr, args: &'a [Arg], span: Span) {
        match callee {
            Expr::Name { ident, .. } => {
                if self.resolves(&ident.text) {
                    return;
                }
                let fix = self.call_fix(&ident.text, ident.span, args, span);
                self.report(
                    codes::UNDEFINED_NAME,
                    format!("`{}` is not defined", ident.text),
                    ident.span,
                    fix,
                );
            }
            Expr::Field { base, field, .. } => match root_ident(callee) {
                Some(root) if !self.is_local(&root.text) => {
                    self.dotted_call(callee, root, args, span);
                }
                _ => {
                    self.expr(base);
                    self.method(field, args.len());
                }
            },
            other => self.expr(other),
        }
    }

    /// The fix for a call to an unknown name.
    fn call_fix(&self, name: &str, name_span: Span, args: &'a [Arg], call: Span) -> Fix {
        if let Some(wyrd) = habits::lookup(habits::NAMES, name) {
            return Fix::rename(name, wyrd, name_span);
        }
        // A standard module's function, called with no `use` of it: the import is what
        // is missing (ADR-0041). Nothing of a standard module is in scope without one.
        if let Some(function) = prelude::STD.iter().find(|f| f.name == name) {
            let import = format!("use {}.{{{name}}}", function.module);
            let (at, after_a_use) = self.module.use_at;
            return Fix {
                description: format!("import it: `{import}`"),
                span: Span::new(at, at),
                replacement: if after_a_use {
                    format!("\n{import}")
                } else {
                    format!("\n\n{import}")
                },
            };
        }
        if let Some(fix) = as_method_call(name, args, call) {
            return fix;
        }
        if let Some(fix) = as_method_with(name, args, call) {
            return fix;
        }
        // What it could have meant takes what the call gives: a near name that takes
        // another count of arguments is not it.
        let given = args.len();
        let mut candidates = self.locals();
        candidates.extend(
            self.module
                .callable
                .iter()
                .copied()
                .filter(|f| self.module.takes.get(f).is_none_or(|takes| *takes == given)),
        );
        if given == 1 {
            candidates.extend(BUILTINS);
        }
        candidates.extend(
            prelude::FUNCTIONS
                .iter()
                .filter(|f| !f.path.contains('.') && f.arity.contains(&given))
                .map(|f| f.path),
        );
        if let Some(near) = closest(name, candidates) {
            return Fix::rename(name, near, name_span);
        }
        // Nothing it could mean: declare it as a hole to implement (§6.6), with
        // parameter names taken from the call where it names them.
        let params: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(i, arg)| match (&arg.name, &arg.value) {
                (Some(label), _) => label.text.clone(),
                (None, Expr::Name { ident, .. }) if is_binding_name(&ident.text) => {
                    ident.text.clone()
                }
                _ => format!("arg{i}"),
            })
            .collect();
        let declaration = format!("fn {name}({}) = ???", params.join(", "));
        Fix {
            description: format!("declare it as a hole to implement: `{declaration}`"),
            span: Span::new(self.module.end, self.module.end),
            replacement: format!("\n\n{declaration}\n"),
        }
    }

    /// A call through a path not rooted at a local: a namespace member (`json.parse`),
    /// an enum variant (`Shape.Circle`), something opaque (an import, an associated
    /// function), or a path whose root is unknown.
    fn dotted_call(&mut self, callee: &'a Expr, root: &'a Ident, args: &'a [Arg], span: Span) {
        let Some(path) = dotted_path(callee) else {
            return;
        };
        // `Issues.label(…)`: a capability the module declares, its type written where a
        // value of it belongs. Its operations are reached only through a value, as the
        // prelude's are.
        if self.module.capabilities.contains(root.text.as_str()) {
            let value = self.value_of(&root.text);
            return self.report(
                codes::UNDEFINED_NAME,
                format!(
                    "`{}` is a capability, not a namespace: its operations are called on a \
                     value of it",
                    root.text
                ),
                root.span,
                Fix::rename(&root.text, &value, root.span),
            );
        }
        if self.resolves(&root.text) {
            return self.path(callee, root);
        }
        // `Fs.read(…)`: a capability's type written where a value of it belongs.
        if let Some(capability) = prelude::capability(&root.text) {
            return self.report(
                codes::UNDEFINED_NAME,
                format!(
                    "`{}` is a capability, not a namespace: its operations are called on \
                     a value of it",
                    root.text
                ),
                root.span,
                Fix::rename(&root.text, capability.holder, root.span),
            );
        }
        let fix = if let Some(wyrd) = habits::lookup(habits::NAMES, &path) {
            Fix::rename(&path, wyrd, callee.span())
        } else if let Some(fix) = as_method_call(&path, args, span) {
            fix
        } else if let Some(fix) = through_type(&root.text, &path, args, span) {
            fix
        } else {
            return self.value_name(root);
        };
        self.report(
            codes::UNDEFINED_NAME,
            format!("`{path}` is not defined"),
            callee.span(),
            fix,
        );
    }

    /// A path rooted at a non-local name: check the member against the namespace or
    /// enum it names. Imports, structs, capabilities, and functions are opaque here.
    fn path(&mut self, expr: &'a Expr, root: &'a Ident) {
        if self.is_local(&root.text) {
            return; // a field of a value: the type checker's to judge
        }
        let Some(path) = dotted_path(expr) else {
            return;
        };
        let mut segments = path.split('.');
        let (Some(_), Some(member)) = (segments.next(), segments.next()) else {
            return;
        };
        let member_span = member_span(expr);
        if let Some(variants) = self.module.enums.get(root.text.as_str()) {
            if !variants.contains(&member) {
                self.unknown_member(&root.text, member, variants, member_span, "variant");
            }
            return;
        }
        let members = namespace_members(&root.text);
        if !members.is_empty() && !self.module.defined.contains(root.text.as_str()) {
            if !members.contains(&member) {
                let qualified = format!("{}.{member}", root.text);
                match habits::lookup(habits::NAMES, &qualified) {
                    Some(wyrd) => self.report(
                        codes::UNKNOWN_MEMBER,
                        format!("`{}` has no member `{member}`", root.text),
                        expr.span(),
                        Fix::rename(&qualified, wyrd, expr.span()),
                    ),
                    None => {
                        self.unknown_member(&root.text, member, &members, member_span, "member");
                    }
                }
            }
            return;
        }
        if !self.resolves(&root.text) {
            self.value_name(root);
        }
    }

    fn unknown_member(
        &mut self,
        owner: &str,
        member: &str,
        members: &[&str],
        at: Span,
        what: &str,
    ) {
        // The message lists every member, so the choice is visible. A near one is
        // offered as the repair; where none is near, none is: the nearest of a far lot
        // is a guess, and `Map.empty` is not `Map.from`.
        let message = format!(
            "`{owner}` has no {what} `{member}`; it has {}",
            members
                .iter()
                .map(|m| format!("`{m}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        match closest(member, members.iter().copied()) {
            Some(near) => self.report(
                codes::UNKNOWN_MEMBER,
                message,
                at,
                Fix::rename(member, near, at),
            ),
            None => self
                .diagnostics
                .push(Diagnostic::error(codes::UNKNOWN_MEMBER, message, at)),
        }
    }

    /// A record literal names a struct.
    fn record_name(&mut self, name: &'a Ident) {
        if self.module.defined.contains(name.text.as_str()) || prelude::record(&name.text).is_some()
        {
            return;
        }
        // An unknown struct with no near name is left to the runtime, which reports it
        // with the literal's location.
        if let Some(near) = closest(&name.text, self.module.structs.iter().copied()) {
            self.report(
                codes::UNDEFINED_NAME,
                format!("there is no struct `{}`", name.text),
                name.span,
                Fix::rename(&name.text, near, name.span),
            );
        }
    }

    /// A method called on a value. Rejected only when the method meant can be named.
    fn method(&mut self, method: &'a Ident, argc: usize) {
        let name = method.text.as_str();
        if prelude::is_method(name)
            || prelude::GOVERNING_METHODS.contains(&name)
            || self.module.declared_methods.contains(name)
        {
            return;
        }
        let meant = habits::lookup(habits::METHODS, name)
            .filter(|wyrd| method_accepts(wyrd, argc))
            .or_else(|| {
                let fits = prelude::METHODS
                    .iter()
                    .filter(|m| m.arity.contains(&argc))
                    .map(|m| m.name);
                closest(name, fits)
            });
        let Some(meant) = meant else {
            // Perhaps a method of a value from outside the module: the run is what
            // finds out, and the report says so.
            self.held.push(Held {
                definition: self.sig.name.text.clone(),
                class: Class::Names,
                span: method.span,
                what: format!(
                    "`.{name}` is a method no type in the prelude or this module has, and \
                     none near it can be named"
                ),
                at_run_time: "the run stops with `W3001` when the call is made, unless the \
                              value it is made on has the method"
                    .to_string(),
            });
            return;
        };
        self.report(
            codes::UNKNOWN_METHOD,
            format!("no type has a method `{name}`; the prelude's is `{meant}`"),
            method.span,
            Fix::rename(name, meant, method.span),
        );
    }
}

/// The span of the second segment of a path expression, `b` in `a.b.c`.
fn member_span(expr: &Expr) -> Span {
    match expr {
        Expr::Field { base, field, .. } => match base.as_ref() {
            Expr::Name { .. } => field.span,
            deeper => member_span(deeper),
        },
        other => other.span(),
    }
}

/// The prelude's value types, and other languages' names for them, which a call can
/// be written through: `Int.to_string(n)`, `Str.len(s)`.
const VALUE_TYPES: &[&str] = &[
    "Int", "Str", "Float", "Bool", "List", "Option", "Result", "String", "Integer", "Double",
    "Boolean", "int", "str", "float", "bool", "string", "list",
];

/// `Int.to_string(n)` → `n.to_str()`, `Str.len(s)` → `s.len()`: a method called
/// through its type's name, as some languages allow. Wyrd calls a method on the value.
fn through_type(root: &str, path: &str, args: &[Arg], call: Span) -> Option<Fix> {
    if !VALUE_TYPES.contains(&root) {
        return None;
    }
    let member = path.strip_prefix(root)?.strip_prefix('.')?;
    let method = habits::lookup(habits::METHODS, member).unwrap_or(member);
    as_method_call(method, args, call)
}

/// `len(xs)` → `xs.len()`, `str(n)` → `n.to_str()`, `Math.max(a, b)` → `a.max(b)`: a
/// free call another language makes where Wyrd has a method on the first argument.
fn as_method_call(name: &str, args: &[Arg], call: Span) -> Option<Fix> {
    let (first, rest) = args.split_first()?;
    let method = habits::lookup(habits::FUNCTIONS_AS_METHODS, name)
        .or_else(|| prelude::is_method(name).then_some(name))?;
    if !method_accepts(method, rest.len()) {
        return None;
    }
    let rewritten = Expr::Call {
        callee: Box::new(Expr::Field {
            base: Box::new(first.value.clone()),
            field: Ident {
                text: method.to_string(),
                span: call,
            },
            span: call,
        }),
        args: rest.to_vec(),
        span: call,
    };
    let text = format_expression(&rewritten, 0);
    Some(Fix {
        description: format!("call it as a method: `{text}`"),
        span: call,
        replacement: text,
    })
}

/// `tail(xs)` → `xs.skip(1)`: a free call another language makes where Wyrd has a
/// method on its one argument that takes arguments of its own.
fn as_method_with(name: &str, args: &[Arg], call: Span) -> Option<Fix> {
    let (_, method, given) = habits::FUNCTIONS_AS_CALLS
        .iter()
        .find(|(foreign, _, _)| *foreign == name)?;
    let [only] = args else {
        return None;
    };
    let receiver = match &only.value {
        value
        @ (Expr::Name { .. } | Expr::Field { .. } | Expr::Call { .. } | Expr::List { .. }) => {
            format_expression(value, 0)
        }
        other => format!("({})", format_expression(other, 0)),
    };
    let text = format!("{receiver}.{method}({given})");
    Some(Fix {
        description: format!("call it as a method: `{text}`"),
        span: call,
        replacement: text,
    })
}

#[cfg(test)]
mod tests {
    use wyrd_syntax::diagnostic::Diagnostic;
    use wyrd_syntax::parse;

    use crate::check_module;

    fn diagnostics(src: &str) -> Vec<Diagnostic> {
        let parsed = parse(src);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        check_module(&parsed.module).diagnostics
    }

    /// Apply the single diagnostic's repair, and require the result to check clean:
    /// the repair has to converge, not just exist.
    fn repaired(src: &str, code: &str) -> String {
        let found = diagnostics(src);
        assert_eq!(found.len(), 1, "expected one diagnostic: {found:#?}");
        assert_eq!(found[0].code, code, "{found:#?}");
        let repair = found[0].repair.as_ref().expect("repair law");
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        let after = diagnostics(&fixed);
        assert!(
            after.is_empty(),
            "the repair must converge:\n{fixed}\n{after:#?}"
        );
        fixed
    }

    fn body(fixed: &str) -> &str {
        fixed
            .split_once("fn main() ")
            .map_or(fixed, |(_, rest)| rest)
    }

    #[test]
    fn a_method_called_through_its_type_is_called_on_the_value() {
        let fixed = repaired("module m\nfn main(n: Int) -> Str { Str.from(n) }", "W0207");
        assert!(fixed.ends_with("-> Str { n.to_str() }"), "{fixed}");
        let fixed = repaired(
            "module m\nfn main(n: Int) -> Str { Int.to_string(n) }",
            "W0207",
        );
        assert!(fixed.ends_with("-> Str { n.to_str() }"), "{fixed}");
        let fixed = repaired("module m\nfn main(s: Str) -> Int { Str.len(s) }", "W0207");
        assert!(fixed.ends_with("-> Int { s.len() }"), "{fixed}");
        let fixed = repaired(
            "module m\nfn main(s: Str) -> Option { Int.parse(s) }",
            "W0207",
        );
        assert!(fixed.ends_with("-> Option { s.to_int() }"), "{fixed}");
    }

    #[test]
    fn another_languages_names_are_renamed_to_wyrds() {
        let cases = [
            ("print(\"hi\")", "io.print(\"hi\")"),
            ("console.log(\"hi\")", "io.print(\"hi\")"),
            ("null", "None"),
            ("True", "true"),
            ("JSON.parse(\"1\")", "json.parse(\"1\")"),
        ];
        for (written, meant) in cases {
            let src = format!("module m\nfn main() uses {{ io.print }} {{ {written} }}");
            let fixed = repaired(&src, "W0207");
            assert!(body(&fixed).contains(meant), "{written}: {fixed}");
        }
    }

    #[test]
    fn a_member_another_language_names_is_renamed() {
        let fixed = repaired("module m\nfn main() { json.loads(\"[1]\") }", "W0209");
        assert!(fixed.contains("json.parse(\"[1]\")"), "{fixed}");
    }

    #[test]
    fn a_free_function_another_language_has_becomes_a_method_call() {
        let cases = [
            ("len(xs)", "xs.len()"),
            ("str(1 + 2)", "(1 + 2).to_str()"),
            ("Math.max(1, 2)", "1.max(2)"),
            ("sorted(xs)", "xs.sorted()"),
        ];
        for (written, meant) in cases {
            let src = format!("module m\nfn main() {{ let xs = [3, 1]\n {written} }}");
            let fixed = repaired(&src, "W0207");
            assert!(fixed.contains(meant), "{written}: {fixed}");
        }
    }

    #[test]
    fn a_method_another_language_names_is_renamed() {
        let cases = [
            ("xs.length()", "xs.len()"),
            ("xs.append(4)", "xs.push(4)"),
            ("\"a\".toUpperCase()", "\"a\".upper()"),
            ("xs.lenn()", "xs.len()"),
        ];
        for (written, meant) in cases {
            let src = format!("module m\nfn main() {{ var xs = [3]\n {written} }}");
            let fixed = repaired(&src, "W0208");
            assert!(fixed.contains(meant), "{written}: {fixed}");
        }
    }

    #[test]
    fn an_unknown_method_with_no_likely_meaning_is_left_to_the_runtime() {
        // `x` states no type, so `frobnicate` may be a method of a value from outside
        // the module, and the checker claims nothing about it.
        assert!(diagnostics("module m\nfn main(x) { x.frobnicate() }").is_empty());
    }

    #[test]
    fn misspellings_of_names_in_scope_are_corrected() {
        let fixed = repaired("module m\nfn main() { let total = 1\n totl + 1 }", "W0207");
        assert!(fixed.contains("total + 1"), "{fixed}");
    }

    #[test]
    fn enum_members_are_checked_and_unqualified_variants_qualified() {
        let src = "module m\nenum Risk { Low, High }\nfn main() { Risk.Lw }";
        assert!(repaired(src, "W0209").contains("Risk.Low"));
        let src = "module m\nenum Risk { Low, High }\nfn main() { High }";
        assert!(repaired(src, "W0207").contains("Risk.High"));
    }

    #[test]
    fn an_unknown_operation_names_the_effects_operations() {
        let src = "module m\nfn main() uses { random } { random.next_float() }";
        let found = diagnostics(src);
        assert_eq!(found[0].code, "W0209");
        assert!(
            found[0].message.contains("`next_int`, `next_u64`"),
            "{found:#?}"
        );
    }

    #[test]
    fn an_unknown_function_is_declared_as_a_hole_to_implement() {
        let src = "module m\nfn main() { let n = 3\n frobnicate(n, 2) }";
        let fixed = repaired(src, "W0207");
        assert!(fixed.ends_with("fn frobnicate(n, arg1) = ???\n"), "{fixed}");
    }

    #[test]
    fn an_unknown_value_becomes_a_parameter() {
        let fixed = repaired("module m\nfn helper(a: Int) { a + widget }", "W0207");
        assert!(fixed.contains("fn helper(a: Int, widget)"), "{fixed}");
    }

    #[test]
    fn assigning_an_unknown_name_declares_it() {
        let fixed = repaired("module m\nfn main() { count = 0\n count }", "W0207");
        assert!(fixed.contains("var count = 0"), "{fixed}");
    }

    #[test]
    fn imports_and_contracts_bring_names_into_scope() {
        let src = "module m\n\
                   use std.time.{Hour, Clock}\n\
                   struct Site { id: SiteId }\n\
                   fn f(site: Site) -> Int\n\
                       requires site.id.valid()\n\
                       ensures result > 0\n\
                   { Clock.make(Hour) + Site.load(\"x\") }";
        assert!(diagnostics(src).is_empty(), "{:#?}", diagnostics(src));
    }

    #[test]
    fn a_missing_capability_is_supplied_as_a_typed_parameter() {
        // There is no ambient filesystem to reach for: `fs` can only be a parameter.
        // Reported once, though two rules see it: the name is undefined, and the
        // function performs `io.fs.read` holding no `Fs`. Both propose this edit.
        let fixed = repaired(
            "module m\nfn load(path: Str) uses { io.fs.read } { fs.read(path) }",
            "W2107",
        );
        assert!(fixed.contains("fn load(path: Str, fs: Fs)"), "{fixed}");
        let fixed = repaired("module m\nfn fetch(url: Str) { net.get(url) }", "W0207");
        assert!(fixed.contains("fn fetch(url: Str, net: Net)"), "{fixed}");
    }

    #[test]
    fn a_capabilitys_type_is_not_a_namespace() {
        let src = "module m\nfn load(fs: Fs) uses { io.fs.read } { Fs.read(\"a\") }";
        let fixed = repaired(src, "W0207");
        assert!(fixed.contains("{ fs.read(\"a\") }"), "{fixed}");
    }

    #[test]
    fn a_declared_capabilitys_type_is_not_a_namespace_either() {
        // M16 found it checked cleanly and stopped at run time (`W3000`). With a
        // parameter of the type in scope, the repair is that parameter.
        let capability =
            "capability Issues { fn label(self, number: Int, label: Str) -> Bool uses { io.net } }\n";
        let src = format!(
            "module m\n{capability}fn triage(tracker: Issues) -> Bool uses {{ io.net }} {{ Issues.label(1, \"bug\") }}"
        );
        let fixed = repaired(&src, "W0207");
        assert!(fixed.contains("{ tracker.label(1, \"bug\") }"), "{fixed}");
        // With none: the value's name, and possession adds that value as a parameter of
        // this capability — not of another that also performs `io.net`, and not charged
        // as `Fs.list`, whose name its operation shares.
        let src = format!(
            "module m\n{capability}capability Shelf {{ fn list(self) -> List uses {{ io.net }} }}\nfn triage() -> List uses {{ io.net }} {{ Shelf.list() }}"
        );
        let mut found = diagnostics(&src);
        let mut codes: Vec<&str> = found.iter().map(|d| d.code).collect();
        codes.sort_unstable();
        assert_eq!(codes, ["W0207", "W2107"], "{found:#?}");
        found.sort_by_key(|d| std::cmp::Reverse(d.repair.as_ref().map(|r| r.span.start)));
        let mut fixed = src.clone();
        for diagnostic in &found {
            let repair = diagnostic.repair.as_ref().expect("repair law");
            let (start, end) = (repair.span.start as usize, repair.span.end as usize);
            fixed = format!("{}{}{}", &fixed[..start], repair.replacement, &fixed[end..]);
        }
        assert!(fixed.contains("fn triage(shelf: Shelf)"), "{fixed}");
        assert!(fixed.contains("{ shelf.list() }"), "{fixed}");
        assert!(diagnostics(&fixed).is_empty(), "{:#?}", diagnostics(&fixed));
    }

    #[test]
    fn other_languages_list_and_text_functions_are_their_methods() {
        // Both were declared as holes before (the second G1 measurement).
        let fixed = repaired("module m\nfn f(i: Int) -> Str { int_to_str(i) }", "W0207");
        assert!(fixed.contains("{ i.to_str() }"), "{fixed}");
        let fixed = repaired("module m\nfn f(xs: List) -> List { tail(xs) }", "W0207");
        assert!(fixed.contains("{ xs.skip(1) }"), "{fixed}");
        let fixed = repaired(
            "module m\nfn f(xs: List, ys: List) -> List { tail(xs ++ ys) }",
            "W0207",
        );
        assert!(fixed.contains("{ (xs ++ ys).skip(1) }"), "{fixed}");
    }

    #[test]
    fn prelude_records_and_capability_operations_resolve() {
        let src = "module m\n\
                   fn mock() { Response { status: 200, headers: Map.new(), body: \"ok\" } }\n\
                   fn all(fs: Fs, net: Net) uses { io.fs.read, io.fs.write, io.net } {\n\
                       [fs.read(\"a\"), fs.write(\"a\", \"b\"), fs.list(\".\"), fs.exists(\"a\"),\n\
                        fs.read_only().read(\"a\"), net.get(\"u\"), net.post(\"u\", \"b\")]\n\
                   }";
        assert!(diagnostics(src).is_empty(), "{:#?}", diagnostics(src));
    }
}

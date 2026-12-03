//! What a function body does that its effect row has to account for (§9.3).
//!
//! Inference needs three facts from each body:
//!
//! - **Calls** to module functions, `f(x)`: the callee's row flows into the caller's.
//! - **References** to module functions as values, `xs.map(f)` or `let g = f`: the
//!   function's row is charged *where the value is made*. Every function value starts
//!   life as such a reference, so wherever it is eventually called, its effects are
//!   already in the row of the code that made it. That is what "a higher-order
//!   function uses whatever its argument uses" (§9.3) comes to without row variables,
//!   and it makes the entry point's row an upper bound on everything a run performs.
//!   Code that only hands a function value on is charged for it too: an
//!   over-approximation, the safe direction for a check that rejects.
//! - **Effects performed directly**: an ambient operation (`io.print(…)`,
//!   `random.next_int(…)`), or an operation on a capability (`api.get(url)`), whose
//!   effects are the ones the capability declares for that operation.
//!
//! The walk is scope-aware, so a local that shadows a function or an effect namespace
//! is treated as the local.
//!
//! Recognising a capability operation needs the receiver's type, and there is no type
//! checker yet. The receiver's type is read from what the tree does say: a parameter's
//! or a struct field's declared type, a record literal, a function's declared return
//! type, and `narrow` / `metered`, which return the kind of capability they were called
//! on. When the receiver's type is unknown, an operation that no built-in method shares
//! a name with is still charged, since only a capability could answer it. One that a
//! built-in shares (`get`) is not, and that is the row's one remaining blind spot. The
//! broker still enforces the authority itself at runtime (§9.4).

use std::collections::{BTreeMap, BTreeSet};

use wyrd_syntax::ast::{Block, Expr, FnBody, FnSig, Item, Module, Path, Pattern, Stmt, Type, UnOp};

use crate::body::is_binding_name;
use crate::imports::Imports;
use crate::prelude;

/// What one function body does, for inference.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Module functions called directly, in source order.
    pub calls: Vec<String>,
    /// Module functions referred to as values, in source order.
    pub references: Vec<String>,
    /// Effects the body performs itself.
    pub direct: BTreeSet<String>,
    /// Parameters with no declared type that a capability operation was called on,
    /// with the capability that operation belongs to: the parameter is the capability,
    /// and only its type is missing. A capability's operation called on its type
    /// (`Shelf.list()`) is here too, as the value name resolution repairs it to
    /// (`shelf`), so possession names that capability and not another.
    pub untyped_holders: Vec<(String, String)>,
    /// The function literals that declare a `uses` row, each with what its own body
    /// does, to be checked against that row.
    pub literals: Vec<Literal>,
    /// Calls the row does not count that may be capability operations (M25): on a
    /// receiver whose type the tree does not say, by a name a built-in method shares
    /// with an operation of a capability in scope. The row's one blind spot, as sites.
    pub uncounted: Vec<Uncounted>,
}

/// A call that may be a capability operation the row does not count.
#[derive(Debug)]
pub(crate) struct Uncounted {
    /// The whole call.
    pub span: wyrd_syntax::Span,
    pub op: String,
    /// The capabilities in scope with an operation of that name.
    pub capabilities: Vec<String>,
}

/// What a function literal that declares its row does.
#[derive(Debug)]
pub(crate) struct Literal {
    pub uses: Vec<Path>,
    /// The `uses { … }` clause.
    pub span: wyrd_syntax::Span,
    pub calls: Vec<String>,
    pub references: Vec<String>,
    pub direct: BTreeSet<String>,
}

/// The module's declarations that names and receiver types resolve against.
pub(crate) struct Declarations<'m> {
    /// Every module function, with the name of its declared return type, if any.
    functions: BTreeMap<&'m str, Option<String>>,
    /// Each capability's operations, with the effects each one declares.
    capabilities: BTreeMap<&'m str, BTreeMap<&'m str, Vec<String>>>,
    /// Each struct's fields, with the names of their declared types.
    structs: BTreeMap<&'m str, BTreeMap<&'m str, String>>,
    /// The standard functions the module imports (ADR-0041): a call of one is the
    /// capability operation it stands for, and is charged as that operation is.
    imports: Imports,
}

impl<'m> Declarations<'m> {
    /// Gather the declarations of `module`. Where a name is defined twice the first
    /// definition wins, as it does in the symbol table.
    pub(crate) fn of(module: &'m Module) -> Self {
        let mut decls = Declarations {
            functions: BTreeMap::new(),
            capabilities: BTreeMap::new(),
            structs: BTreeMap::new(),
            imports: Imports::of(module),
        };
        for item in &module.items {
            match item {
                Item::Fn { sig, .. } => {
                    decls
                        .functions
                        .entry(&sig.name.text)
                        .or_insert_with(|| sig.ret.as_ref().map(type_name));
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    let ops = operations
                        .iter()
                        .map(|op| {
                            let uses = op.uses.iter().map(Path::dotted).collect();
                            (op.name.text.as_str(), uses)
                        })
                        .collect();
                    decls.capabilities.entry(&name.text).or_insert(ops);
                }
                Item::Struct { name, fields, .. } => {
                    let fields = fields
                        .iter()
                        .map(|field| (field.name.text.as_str(), type_name(&field.ty)))
                        .collect();
                    decls.structs.entry(&name.text).or_insert(fields);
                }
                Item::Use { .. } | Item::Enum { .. } | Item::Trait { .. } => {}
            }
        }
        // The prelude's capabilities and records are in scope in every module, unless
        // the module defines something of the same name, which then is what the name
        // means there.
        let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
        for capability in prelude::CAPABILITIES {
            if !defined.contains(capability.name) {
                let ops = capability
                    .operations
                    .iter()
                    .map(|op| (op.name, vec![op.effect.to_string()]))
                    .collect();
                decls.capabilities.insert(capability.name, ops);
            }
        }
        for record in prelude::RECORDS {
            if !defined.contains(record.name) {
                let fields = record
                    .fields
                    .iter()
                    .map(|(field, ty)| (*field, (*ty).to_string()))
                    .collect();
                decls.structs.insert(record.name, fields);
            }
        }
        decls
    }

    /// The effects each capability in scope authorizes: the union of its operations'.
    pub(crate) fn authority(&self) -> BTreeMap<&'m str, BTreeSet<String>> {
        self.capabilities
            .iter()
            .map(|(name, ops)| (*name, ops.values().flatten().cloned().collect()))
            .collect()
    }

    /// The capabilities a value of type `ty` holds: itself if it is one, and those of
    /// its fields if it is a record (`struct Ctx { net: Net }`, the prelude's
    /// `RootCaps`).
    pub(crate) fn capabilities_held_by(&self, ty: &str) -> BTreeSet<&'m str> {
        let mut held = BTreeSet::new();
        self.collect_held(ty, 0, &mut held);
        held
    }

    fn collect_held(&self, ty: &str, depth: usize, held: &mut BTreeSet<&'m str>) {
        if let Some((name, _)) = self.capabilities.get_key_value(ty) {
            held.insert(*name);
        } else if let Some(fields) = self.structs.get(ty) {
            // Records may nest, and a record may (wrongly) contain itself; the depth
            // bound keeps this terminating either way.
            if depth < 8 {
                for field_type in fields.values() {
                    self.collect_held(field_type, depth + 1, held);
                }
            }
        }
    }
}

/// The name a type is known by, looking through `&` / `&mut`.
pub(crate) fn type_name(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.dotted(),
        Type::Ref { inner, .. } => type_name(inner),
    }
}

/// `IssueTracker` → `issue_tracker`: the name a value of a type goes by.
pub(crate) fn snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `a.b.c` for a chain of field accesses rooted at a name.
pub(crate) fn dotted_path(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name { ident, .. } => Some(ident.text.clone()),
        Expr::Field { base, field, .. } => Some(format!("{}.{}", dotted_path(base)?, field.text)),
        _ => None,
    }
}

/// The facts for one function: its contracts and its body, walked with its parameters
/// in scope.
pub(crate) fn facts(sig: &FnSig, body: &FnBody, decls: &Declarations) -> Facts {
    let mut walker = Walker {
        decls,
        scopes: vec![Vec::new()],
        facts: Facts::default(),
    };
    for param in &sig.params {
        walker.bind(&param.name.text, param.ty.as_ref().map(type_name));
    }
    // Contract clauses are evaluated when checked, so what they do counts as surely as
    // what the body does (§6.4).
    for contract in sig.requires.iter().chain(&sig.ensures) {
        walker.expr(contract);
    }
    if let FnBody::Block { block } = body {
        walker.block(block);
    }
    walker.facts
}

struct Walker<'a, 'd> {
    decls: &'d Declarations<'d>,
    /// Lexical scopes, innermost last: each local, and its type's name where known.
    scopes: Vec<Vec<(&'a str, Option<String>)>>,
    facts: Facts,
}

impl<'a> Walker<'a, '_> {
    fn bind(&mut self, name: &'a str, ty: Option<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name, ty));
        }
    }

    /// The innermost local called `name`, with its type's name if known.
    fn local(&self, name: &str) -> Option<&Option<String>> {
        self.scopes.iter().rev().find_map(|scope| {
            scope
                .iter()
                .rev()
                .find(|(bound, _)| *bound == name)
                .map(|(_, ty)| ty)
        })
    }

    /// Whether `name` refers to a module function here: defined, and not shadowed.
    fn module_fn(&self, name: &str) -> bool {
        self.local(name).is_none() && self.decls.functions.contains_key(name)
    }

    fn bind_pattern(&mut self, pattern: &'a Pattern) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
                self.bind(&ident.text, None);
            }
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
                    // The initializer is evaluated before the name is in scope.
                    self.expr(value);
                    let ty = self.type_of(value);
                    self.bind(&name.text, ty);
                }
                Stmt::Expr { expr, .. } => self.expr(expr),
                Stmt::Assign { target, value, .. } => {
                    self.expr(target);
                    self.expr(value);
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
            Expr::Name { ident, .. } => {
                if self.module_fn(&ident.text) {
                    self.facts.references.push(ident.text.clone());
                }
            }
            Expr::Call {
                callee, args, span, ..
            } => {
                match callee.as_ref() {
                    Expr::Name { ident, .. } => {
                        if self.module_fn(&ident.text) {
                            self.facts.calls.push(ident.text.clone());
                        } else if self.local(&ident.text).is_none() {
                            self.std_call(&ident.text, args);
                        }
                    }
                    Expr::Field { base, field, .. } => {
                        self.dotted_call(callee, base, &field.text, *span);
                        self.expr(base);
                    }
                    other => self.expr(other),
                }
                for arg in args {
                    self.expr(&arg.value);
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
                self.scopes.push(Vec::new());
                self.bind(&var.text, None);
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
            // A function literal's body is charged here, where the literal is made —
            // the same rule as a reference to a named function. One that declares its
            // row is charged that row, as a named function is, and its body is kept
            // apart to be checked against it.
            Expr::Closure { .. } => self.closure(expr),
            Expr::Handle { body, arms, .. } => {
                // The arms' operation clauses name what they answer; they perform
                // nothing. A `handle` does not yet subtract what it discharges, so the
                // row stays an over-approximation.
                self.expr(body);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    for param in &arm.params {
                        self.bind(&param.text, None);
                    }
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            other => other.for_each_child(&mut |child| self.expr(child)),
        }
    }

    /// A function literal: its parameters bind afresh, and what it does is charged to
    /// the body it is made in. One that declares a row is charged that row too, as a
    /// named function is, and keeps what its own body does to be checked against it.
    fn closure(&mut self, closure: &'a Expr) {
        let Expr::Closure {
            params,
            body,
            uses,
            uses_span,
            ..
        } = closure
        else {
            return;
        };
        let bound = params
            .iter()
            .map(|p| (p.name.text.as_str(), p.ty.as_ref().map(type_name)))
            .collect();
        let outer = uses_span.map(|_| std::mem::take(&mut self.facts));
        self.scopes.push(bound);
        self.block(body);
        self.scopes.pop();
        let (Some(outer), Some(span)) = (outer, uses_span) else {
            return;
        };
        let own = std::mem::replace(&mut self.facts, outer);
        self.facts.calls.extend(own.calls.iter().cloned());
        self.facts.references.extend(own.references.iter().cloned());
        self.facts.direct.extend(own.direct.iter().cloned());
        self.facts.direct.extend(uses.iter().map(Path::dotted));
        self.facts.untyped_holders.extend(own.untyped_holders);
        self.facts.uncounted.extend(own.uncounted);
        self.facts.literals.extend(own.literals);
        self.facts.literals.push(Literal {
            uses: uses.clone(),
            span: *span,
            calls: own.calls,
            references: own.references,
            direct: own.direct,
        });
    }

    /// A call of a standard function the module imports, by the name it goes by here
    /// (ADR-0041): charged as the capability operation it stands for, whichever
    /// capability it is given, since no other could answer it. An untyped parameter
    /// given as that capability is one, with only its type missing.
    fn std_call(&mut self, name: &str, args: &'a [wyrd_syntax::ast::Arg]) {
        let decls = self.decls;
        let Some(function) = decls.imports.get(name) else {
            return;
        };
        let Some(uses) = decls
            .capabilities
            .get(function.capability)
            .and_then(|ops| ops.get(function.operation))
        else {
            return;
        };
        self.facts.direct.extend(uses.iter().cloned());
        let given = args.iter().find(|arg| {
            arg.name
                .as_ref()
                .is_some_and(|label| label.text == function.receiver)
        });
        if let Some(param) = given.and_then(|arg| self.untyped_parameter(&arg.value)) {
            self.facts
                .untyped_holders
                .push((param.to_string(), function.capability.to_string()));
        }
    }

    /// Record the effects a dotted call performs itself: an ambient operation, or an
    /// operation on a capability.
    fn dotted_call(&mut self, callee: &Expr, base: &Expr, op: &str, span: wyrd_syntax::Span) {
        if let Some(path) = dotted_path(callee) {
            let root = path.split('.').next().unwrap_or_default();
            if let Some(operation) = prelude::operation(&path) {
                if self.local(root).is_none() {
                    self.facts.direct.insert(operation.effect.to_string());
                    return;
                }
            }
        }
        if prelude::GOVERNING_METHODS.contains(&op) {
            return; // attenuation and revocation reach nothing outside the broker
        }
        // `Issues.label(…)`, a capability's operation called on its type: name
        // resolution rejects it, and repairs it to a value of that capability. Charged
        // as that call is, not as every capability with an operation of the name.
        if let Expr::Name { ident, .. } = base {
            if self.local(&ident.text).is_none() {
                if let Some(ops) = self.decls.capabilities.get(ident.text.as_str()) {
                    if let Some(uses) = ops.get(op) {
                        self.facts.direct.extend(uses.iter().cloned());
                        let value = snake_case(&ident.text);
                        self.facts.untyped_holders.push((value, ident.text.clone()));
                    }
                    return;
                }
            }
        }
        let receiver = self.type_of(base);
        match receiver.as_deref() {
            Some(ty) if self.decls.capabilities.contains_key(ty) => {
                if let Some(uses) = self.decls.capabilities[ty].get(op) {
                    self.facts.direct.extend(uses.iter().cloned());
                }
            }
            // A struct is not a capability, so its methods are not operations.
            Some(ty) if self.decls.structs.contains_key(ty) => {}
            // An unknown receiver: only a capability can answer an operation that no
            // built-in method shares a name with. One a built-in shares is the row's
            // blind spot: it is not counted, and the report lists where it is.
            None if prelude::is_method(op) => {
                let capabilities: Vec<String> = self
                    .decls
                    .capabilities
                    .iter()
                    .filter(|(_, ops)| ops.contains_key(op))
                    .map(|(capability, _)| (*capability).to_string())
                    .collect();
                if !capabilities.is_empty() {
                    self.facts.uncounted.push(Uncounted {
                        span,
                        op: op.to_string(),
                        capabilities,
                    });
                }
            }
            _ => {
                if !prelude::is_method(op) {
                    let decls = self.decls;
                    for (capability, ops) in &decls.capabilities {
                        if let Some(uses) = ops.get(op) {
                            self.facts.direct.extend(uses.iter().cloned());
                            if let Some(param) = self.untyped_parameter(base) {
                                self.facts
                                    .untyped_holders
                                    .push((param.to_string(), (*capability).to_string()));
                            }
                        }
                    }
                }
            }
        }
    }

    /// The parameter `expr` names, if it is one declared without a type.
    fn untyped_parameter(&self, expr: &Expr) -> Option<&'a str> {
        let Expr::Name { ident, .. } = expr else {
            return None;
        };
        // Parameters are the outermost scope; an inner binding of the same name hides
        // the parameter, and then it is not the parameter being called on.
        for (depth, scope) in self.scopes.iter().enumerate().rev() {
            let found = scope.iter().rev().find(|(bound, _)| *bound == ident.text);
            if let Some((name, ty)) = found {
                return (depth == 0 && ty.is_none()).then_some(*name);
            }
        }
        None
    }

    /// The name of `expr`'s type, where the tree says what it is.
    fn type_of(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name { ident, .. } => self.local(&ident.text).cloned().flatten(),
            Expr::Unary {
                op: UnOp::Ref | UnOp::RefMut,
                expr,
                ..
            } => self.type_of(expr),
            Expr::Field { base, field, .. } => {
                let owner = self.type_of(base)?;
                self.decls
                    .structs
                    .get(owner.as_str())?
                    .get(field.text.as_str())
                    .cloned()
            }
            Expr::Record { name, .. } => Some(name.text.clone()),
            Expr::Call { callee, .. } => match callee.as_ref() {
                Expr::Name { ident, .. } if self.module_fn(&ident.text) => self
                    .decls
                    .functions
                    .get(ident.text.as_str())
                    .cloned()
                    .flatten(),
                Expr::Field { base, field, .. }
                    if matches!(field.text.as_str(), "narrow" | "metered" | "read_only") =>
                {
                    let ty = self.type_of(base)?;
                    self.decls
                        .capabilities
                        .contains_key(ty.as_str())
                        .then_some(ty)
                }
                _ => None,
            },
            _ => None,
        }
    }
}

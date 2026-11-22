//! The obligation report (§11.1, M25): for each definition, what the checker held it
//! to, class by class, at the grade it holds it, and where it left a check to the run.
//!
//! Obligations come in three classes (§11.1):
//!
//! - **Structural**: names, effect rows, capability possession, handlers, the body rules,
//!   stated types, and exhaustiveness, checked by the compiler with no hints. A class is
//!   `total` on a definition when the checker held all of it there; `left to run time`
//!   when it held all of it but the sites listed, each with what holds it when the
//!   program runs; `gradual` for stated types, held where the checker sees both sides
//!   (ADR-0010); and `not checked` for exhaustiveness, which the checker does not have
//!   yet, wherever a `match` has no catch-all arm. Affinity and resources, shapes, and
//!   index bounds are not in the language, and are reported as absent.
//! - **Arithmetic-shallow** and **deep**: a definition's `requires` and `ensures`
//!   clauses, sorted by what could discharge them: a solver for linear arithmetic over
//!   what the clause names, property tests for the rest. Neither exists yet, and the
//!   interpreter does not evaluate a contract, so every clause is reported as stated.
//!
//! Nothing here is reported as proved (§11.1's honesty requirement). The sites a class
//! leaves to the run are found where the checker leaves them, not estimated: they are
//! collected as data beside the diagnostics, and none of them is a diagnostic.

use serde::Serialize;
use wyrd_syntax::ast::{BinOp, Expr, FnBody, FnSig, Item, Lit, Module, Pattern, UnOp};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::body::is_binding_name;
use crate::{Checked, EffectRow, EffectSource};

/// A check the checker left to the run: in which definition, of which class, where,
/// what was left, and what holds it when the program runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Held {
    /// The definition it is in: a function, by name.
    pub definition: String,
    pub class: Class,
    pub span: Span,
    /// What was left, in a sentence.
    pub what: String,
    /// What holds it when the program runs, in a sentence.
    pub at_run_time: String,
}

/// The structural classes of obligation the checker has (§11.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Names,
    Effects,
    Capabilities,
    Handlers,
    Bodies,
    Types,
    Exhaustiveness,
}

impl Class {
    /// Every class, in the order a report lists them.
    pub const ALL: [Class; 7] = [
        Class::Names,
        Class::Effects,
        Class::Capabilities,
        Class::Handlers,
        Class::Bodies,
        Class::Types,
        Class::Exhaustiveness,
    ];

    /// How a report names the class.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Class::Names => "names",
            Class::Effects => "effects",
            Class::Capabilities => "capabilities",
            Class::Handlers => "handlers",
            Class::Bodies => "bodies",
            Class::Types => "stated types",
            Class::Exhaustiveness => "exhaustiveness",
        }
    }

    /// The diagnostics the checker holds the class with.
    #[must_use]
    pub fn codes(self) -> &'static [&'static str] {
        match self {
            Class::Names => &["W0200", "W0207", "W0208", "W0209"],
            Class::Effects => &["W0201"],
            Class::Capabilities => &["W2107", "W2109"],
            Class::Handlers => &["W0202", "W0203"],
            Class::Bodies => &["W0204", "W0205", "W0206"],
            Class::Types => &[
                "W0210", "W0211", "W0212", "W0213", "W0214", "W0215", "W0216", "W0217", "W0218",
                "W0219", "W0220",
            ],
            Class::Exhaustiveness => &[],
        }
    }
}

/// The structural classes a program cannot carry yet, because the language does not
/// have what they are about (§11.1).
pub const ABSENT: [&str; 3] = ["affinity and resources", "shapes", "index bounds"];

/// How far a class is held on one definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    /// Held on the whole definition.
    Total,
    /// Held on the whole definition but the sites listed.
    LeftToRunTime,
    /// Stated types: held where the checker sees both sides.
    Gradual,
    /// Not checked, at the sites listed.
    NotChecked,
}

impl Grade {
    /// How a report names the grade.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Grade::Total => "total",
            Grade::LeftToRunTime => "left to run time",
            Grade::Gradual => "gradual",
            Grade::NotChecked => "not checked",
        }
    }
}

/// One class on one definition: its grade, and the sites it left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graded {
    pub class: Class,
    pub grade: Grade,
    pub held: Vec<Held>,
}

/// What could discharge a contract clause (§11.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Linear arithmetic and comparisons over what the clause names, joined by `&&`,
    /// `||`, and `!`: a solver's, with no hints.
    Arithmetic,
    /// Anything else: property tests', or a proof's.
    Deep,
}

/// A `requires` or `ensures` clause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    /// `requires` or `ensures`.
    pub clause: &'static str,
    /// The clause as the canonical form writes it.
    pub text: String,
    pub tier: Tier,
    pub span: Span,
}

/// One definition's obligations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    /// `fn` for a function with a body, `hole` for one declared `= ???`, and otherwise
    /// what the item is: `struct`, `enum`, `capability`, `trait`.
    pub kind: &'static str,
    pub span: Span,
    /// A function's effect row, and whether it was declared or inferred.
    pub row: Option<(EffectRow, EffectSource)>,
    /// Each structural class, for a function with a body; none otherwise.
    pub classes: Vec<Graded>,
    /// A function's expressions, and how many of them the checker typed.
    pub typed: Option<(usize, usize)>,
    /// The handler arms the definition installs.
    pub handler_arms: usize,
    pub contracts: Vec<Contract>,
}

impl Definition {
    /// The sites of `class` it left to run time, or did not check.
    #[must_use]
    pub fn held(&self, class: Class) -> &[Held] {
        self.classes
            .iter()
            .find(|graded| graded.class == class)
            .map_or(&[], |graded| graded.held.as_slice())
    }

    /// The definition's obligations in a line, as `wyrd admit` records them.
    #[must_use]
    pub fn line(&self) -> String {
        match self.kind {
            "fn" => {}
            "hole" => {
                return format!(
                    "a hole: its signature is checked, and its body is not written; {}",
                    contracts_line(&self.contracts)
                )
            }
            kind => return format!("a {kind}: a declaration, with no body to check"),
        }
        let left: usize = [Class::Names, Class::Effects, Class::Capabilities]
            .iter()
            .map(|class| self.held(*class).len())
            .sum();
        let matches = self.held(Class::Exhaustiveness).len();
        let (expressions, typed) = self.typed.unwrap_or((0, 0));
        format!(
            "structural: total{}; types gradual, {typed} of {expressions} expressions \
             typed{}; {}",
            except(left, matches),
            not_held(self.held(Class::Types).len()),
            contracts_line(&self.contracts)
        )
    }
}

/// A module's obligations, definition by definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub definitions: Vec<Definition>,
}

/// What a report comes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// Functions with a body: the definitions every structural class is held on.
    pub functions: usize,
    pub holes: usize,
    /// Structs, enums, capabilities, and traits.
    pub declarations: usize,
    /// Sites names, effects, and capabilities left to run time.
    pub left_to_run_time: usize,
    /// Sites where a stated type is not held.
    pub types_not_held: usize,
    /// `match`es with no catch-all arm, whose exhaustiveness nothing checks.
    pub unchecked_matches: usize,
    pub expressions: usize,
    pub typed: usize,
    /// Contract clauses, by tier. None is discharged or property-tested yet.
    pub arithmetic: usize,
    pub deep: usize,
}

impl Report {
    /// What the report comes to.
    #[must_use]
    pub fn summary(&self) -> Summary {
        let mut summary = Summary::default();
        for definition in &self.definitions {
            match definition.kind {
                "fn" => summary.functions += 1,
                "hole" => summary.holes += 1,
                _ => summary.declarations += 1,
            }
            summary.left_to_run_time += [Class::Names, Class::Effects, Class::Capabilities]
                .iter()
                .map(|class| definition.held(*class).len())
                .sum::<usize>();
            summary.types_not_held += definition.held(Class::Types).len();
            summary.unchecked_matches += definition.held(Class::Exhaustiveness).len();
            if let Some((expressions, typed)) = definition.typed {
                summary.expressions += expressions;
                summary.typed += typed;
            }
            for contract in &definition.contracts {
                match contract.tier {
                    Tier::Arithmetic => summary.arithmetic += 1,
                    Tier::Deep => summary.deep += 1,
                }
            }
        }
        summary
    }
}

impl Summary {
    /// The report in a line, in the form §11.1 gives it: each class with its grade, and
    /// nothing called proved.
    #[must_use]
    pub fn line(&self) -> String {
        let holes = match self.holes {
            0 => String::new(),
            1 => " and 1 hole".to_string(),
            n => format!(" and {n} holes"),
        };
        format!(
            "structural: total over {}{holes}{}; types gradual, {} of {} expressions \
             typed{}; {}; {}",
            counted(self.functions, "function"),
            except(self.left_to_run_time, self.unchecked_matches),
            self.typed,
            self.expressions,
            not_held(self.types_not_held),
            arithmetic_line(self.arithmetic),
            deep_line(self.deep),
        )
    }
}

fn counted(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// What a structural `total` is held except for.
fn except(left: usize, matches: usize) -> String {
    let mut parts = Vec::new();
    if left > 0 {
        parts.push(format!("{} left to run time", counted(left, "site")));
    }
    if matches > 0 {
        let noun = if matches == 1 { "`match`" } else { "`match`es" };
        parts.push(format!("{matches} {noun} with no catch-all, unchecked"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" except {}", parts.join(" and "))
    }
}

fn not_held(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        format!(", {} not held", counted(n, "site"))
    }
}

fn arithmetic_line(n: usize) -> String {
    if n == 0 {
        "arithmetic: none stated".to_string()
    } else {
        format!("arithmetic: {n} stated, 0 discharged")
    }
}

fn deep_line(n: usize) -> String {
    if n == 0 {
        "deep: none stated".to_string()
    } else {
        format!("deep: {n} stated, 0 property-tested")
    }
}

fn contracts_line(contracts: &[Contract]) -> String {
    let arithmetic = contracts
        .iter()
        .filter(|c| c.tier == Tier::Arithmetic)
        .count();
    let deep = contracts.len() - arithmetic;
    format!("{}; {}", arithmetic_line(arithmetic), deep_line(deep))
}

/// The obligations of every definition in `module`, as `checked` found them. A module
/// the checker rejected has diagnostics to fix first, and its report means little.
#[must_use]
pub fn report(module: &Module, checked: &Checked) -> Report {
    let definitions = module
        .items
        .iter()
        .filter_map(|item| definition(item, checked))
        .collect();
    Report { definitions }
}

fn definition(item: &Item, checked: &Checked) -> Option<Definition> {
    let name = item.name()?.to_string();
    let Item::Fn { sig, body, .. } = item else {
        return Some(Definition {
            name,
            kind: item.kind(),
            span: item.span(),
            row: None,
            classes: Vec::new(),
            typed: None,
            handler_arms: 0,
            contracts: Vec::new(),
        });
    };
    let contracts = contracts(sig);
    let row = checked
        .functions
        .iter()
        .find(|f| f.name == name)
        .map(|f| (f.row.clone(), f.source));
    let FnBody::Block { block } = body else {
        return Some(Definition {
            name,
            kind: "hole",
            span: item.span(),
            row,
            classes: Vec::new(),
            typed: None,
            handler_arms: 0,
            contracts,
        });
    };
    let mut matches = Vec::new();
    let mut handler_arms = 0;
    for contract in sig.requires.iter().chain(&sig.ensures) {
        walk(contract, &name, &mut matches, &mut handler_arms);
    }
    block.for_each_expr(&mut |expr| walk(expr, &name, &mut matches, &mut handler_arms));
    let classes = Class::ALL
        .iter()
        .map(|&class| {
            let held: Vec<Held> = if class == Class::Exhaustiveness {
                matches.clone()
            } else {
                checked
                    .held
                    .iter()
                    .filter(|h| h.definition == name && h.class == class)
                    .cloned()
                    .collect()
            };
            let grade = match class {
                Class::Types => Grade::Gradual,
                Class::Exhaustiveness if !held.is_empty() => Grade::NotChecked,
                _ if !held.is_empty() => Grade::LeftToRunTime,
                _ => Grade::Total,
            };
            Graded { class, grade, held }
        })
        .collect();
    let typed = checked
        .typed
        .iter()
        .find(|t| t.name == name)
        .map(|t| (t.expressions, t.typed));
    Some(Definition {
        name,
        kind: "fn",
        span: item.span(),
        row,
        classes,
        typed,
        handler_arms,
        contracts,
    })
}

/// Every `match` with no catch-all arm in `expr`, and every handler arm.
fn walk(expr: &Expr, definition: &str, matches: &mut Vec<Held>, handler_arms: &mut usize) {
    match expr {
        Expr::Match { arms, span, .. } if !arms.iter().any(|arm| catches_all(&arm.pattern)) => {
            matches.push(Held {
                definition: definition.to_string(),
                class: Class::Exhaustiveness,
                span: *span,
                what: "a `match` with no catch-all arm: nothing checks that its arms cover \
                       every value it can be given"
                    .to_string(),
                at_run_time: "the run stops with `W3008` when no arm matches".to_string(),
            });
        }
        Expr::Handle { arms, .. } => *handler_arms += arms.len(),
        _ => {}
    }
    expr.for_each_child(&mut |child| walk(child, definition, matches, handler_arms));
}

/// Whether a pattern matches every value: `_`, or a name it binds.
fn catches_all(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Wildcard { .. } => true,
        Pattern::Ident { ident, .. } => is_binding_name(&ident.text),
        Pattern::Ctor { .. } | Pattern::Lit { .. } => false,
    }
}

/// A function's contract clauses, each with the tier that could discharge it.
fn contracts(sig: &FnSig) -> Vec<Contract> {
    let clause = |clause: &'static str, expr: &Expr| Contract {
        clause,
        text: format_expression(expr, 0),
        tier: tier(expr),
        span: expr.span(),
    };
    sig.requires
        .iter()
        .map(|expr| clause("requires", expr))
        .chain(sig.ensures.iter().map(|expr| clause("ensures", expr)))
        .collect()
}

/// Which tier could discharge a clause: arithmetic, if it is linear arithmetic and
/// comparisons over what it names, joined by `&&`, `||`, and `!`; deep otherwise.
#[must_use]
pub fn tier(clause: &Expr) -> Tier {
    if shallow(clause) {
        Tier::Arithmetic
    } else {
        Tier::Deep
    }
}

/// A condition a solver for linear arithmetic could decide with no hints.
fn shallow(expr: &Expr) -> bool {
    match expr {
        Expr::Lit {
            value: Lit::Bool { .. },
            ..
        } => true,
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => shallow(expr),
        Expr::Binary { op, lhs, rhs, .. } => match op {
            BinOp::And | BinOp::Or => shallow(lhs) && shallow(rhs),
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                linear(lhs) && linear(rhs)
            }
            _ => false,
        },
        _ => false,
    }
}

/// A linear integer term: a whole number, what the clause names, a field of it, or a
/// measure of it taken with no arguments (`batch.len()`), summed, negated, or scaled by
/// a whole number.
fn linear(expr: &Expr) -> bool {
    match expr {
        Expr::Lit {
            value: Lit::Int { .. },
            ..
        }
        | Expr::Name { .. } => true,
        Expr::Field { base, .. } => linear(base),
        Expr::Call { callee, args, .. } if args.is_empty() => {
            matches!(callee.as_ref(), Expr::Field { base, .. } if linear(base))
        }
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => linear(expr),
        Expr::Binary { op, lhs, rhs, .. } => match op {
            BinOp::Add | BinOp::Sub => linear(lhs) && linear(rhs),
            BinOp::Mul => (whole(lhs) && linear(rhs)) || (linear(lhs) && whole(rhs)),
            _ => false,
        },
        _ => false,
    }
}

fn whole(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Lit {
            value: Lit::Int { .. },
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_syntax::parse;

    fn clause(src: &str) -> Tier {
        let parsed = parse(&format!(
            "module m\nfn f(n: Int, xs: List) -> Int\n    requires {src}\n{{ n }}\n"
        ));
        assert!(!parsed.has_errors(), "{src}: {:?}", parsed.diagnostics);
        let Item::Fn { sig, .. } = &parsed.module.items[0] else {
            panic!("a function");
        };
        tier(&sig.requires[0])
    }

    #[test]
    fn a_clause_of_linear_arithmetic_is_the_solvers_and_anything_else_is_deep() {
        for shallow in [
            "n > 0",
            "n >= 0 && n < 10",
            "xs.len() > 0",
            "2 * n + 1 <= xs.len()",
            "!(n == 3)",
            "n != -1 || true",
        ] {
            assert_eq!(clause(shallow), Tier::Arithmetic, "{shallow}");
        }
        for deep in [
            "n * n > 0",
            "n / 2 > 0",
            "xs.contains(n)",
            "valid(n)",
            "xs.len()",
            "n % 2 == 0",
        ] {
            assert_eq!(clause(deep), Tier::Deep, "{deep}");
        }
    }

    /// The report of `src`, which must check clean.
    fn reported(src: &str) -> Report {
        let parsed = parse(src);
        assert!(!parsed.has_errors(), "{src}\n{:#?}", parsed.diagnostics);
        let checked = crate::check_module(&parsed.module);
        assert!(
            checked.diagnostics.is_empty(),
            "{src}\n{:#?}",
            checked.diagnostics
        );
        report(&parsed.module, &checked)
    }

    /// The one site `src`'s function `f` leaves, which must be of `class`, at `at`.
    fn one_site(src: &str, class: Class, at: &str) -> Held {
        let report = reported(src);
        let f = report
            .definitions
            .iter()
            .find(|d| d.name == "f")
            .expect("a function `f`");
        let sites: Vec<&Held> = f.classes.iter().flat_map(|graded| &graded.held).collect();
        assert_eq!(sites.len(), 1, "{src}\n{sites:#?}");
        let site = sites[0].clone();
        assert_eq!(site.class, class, "{src}\n{site:#?}");
        assert_eq!(
            &src[site.span.start as usize..site.span.end as usize],
            at,
            "{src}"
        );
        let graded = f.classes.iter().find(|g| g.class == class).unwrap();
        let expected = match class {
            Class::Types => Grade::Gradual,
            Class::Exhaustiveness => Grade::NotChecked,
            _ => Grade::LeftToRunTime,
        };
        assert_eq!(graded.grade, expected, "{src}");
        site
    }

    #[test]
    fn a_function_with_nothing_left_is_total_in_every_class_it_has() {
        let report = reported("module m\nfn f(n: Int) -> Int { n + 1 }\n");
        let f = &report.definitions[0];
        for graded in &f.classes {
            let expected = if graded.class == Class::Types {
                Grade::Gradual
            } else {
                Grade::Total
            };
            assert_eq!(graded.grade, expected, "{:?}", graded.class);
            assert!(graded.held.is_empty(), "{graded:?}");
        }
        assert_eq!(f.typed, Some((3, 3)));
        assert_eq!(
            report.summary().line(),
            "structural: total over 1 function; types gradual, 3 of 3 expressions typed; \
             arithmetic: none stated; deep: none stated"
        );
    }

    #[test]
    fn each_check_the_checker_leaves_to_the_run_is_a_site_of_its_class() {
        let site = one_site(
            "module m\nfn f(x) { x.frobnicate() }\n",
            Class::Names,
            "frobnicate",
        );
        assert!(site.at_run_time.contains("W3001"), "{site:?}");
        let site = one_site(
            "module m\nfn f(net) { net.get(\"http://a.example/\") }\n",
            Class::Effects,
            "net.get(\"http://a.example/\")",
        );
        assert!(site.what.contains("`Net`"), "{site:?}");
        let site = one_site(
            "module m\nfn g(fs: Fs) -> Int { 1 }\nfn f() -> Int { g() }\n",
            Class::Capabilities,
            "g()",
        );
        assert!(site.what.contains("`fs: Fs`"), "{site:?}");
        let site = one_site(
            "module m\nfn f() {\n    var xs = [1]\n    xs.push()\n}\n",
            Class::Types,
            "xs.push()",
        );
        assert!(site.at_run_time.contains("W3007"), "{site:?}");
        let site = one_site(
            "module m\nstruct P { x: Int, y: Int }\nfn f() -> P { P { x: 1 } }\n",
            Class::Types,
            "P { x: 1 }",
        );
        assert!(site.what.contains("`y`"), "{site:?}");
        one_site(
            "module m\nfn f(n: Int) -> Int {\n    var x = n\n    x = x + 1\n}\n",
            Class::Types,
            "{\n    var x = n\n    x = x + 1\n}",
        );
        let site = one_site(
            "module m\nfn f(o) {\n    match o {\n        Some(x) -> x,\n        None -> 0,\n    }\n}\n",
            Class::Exhaustiveness,
            "match o {\n        Some(x) -> x,\n        None -> 0,\n    }",
        );
        assert!(site.at_run_time.contains("W3008"), "{site:?}");
    }

    #[test]
    fn a_call_on_a_receiver_the_walker_knows_is_not_left_as_an_operation() {
        // `m` is a map: its `get` is the map's, whatever capability has one.
        let report = reported(
            "module m\nfn f() {\n    let m = Map.from([[\"k\", 1]])\n    m.get(\"k\")\n}\n",
        );
        assert!(report.definitions[0].held(Class::Effects).is_empty());
        // A `match` with a catch-all needs no exhaustiveness check.
        let report = reported(
            "module m\nfn f(o) {\n    match o {\n        Some(x) -> x,\n        other -> 0,\n    }\n}\n",
        );
        assert!(report.definitions[0].held(Class::Exhaustiveness).is_empty());
    }

    #[test]
    fn holes_and_declarations_are_reported_for_what_they_are() {
        let report = reported(
            "module m\nstruct P { x: Int }\nfn f(n: Int) -> Int\n    requires n > 0\n    = ???\n",
        );
        let kinds: Vec<&str> = report.definitions.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, ["struct", "hole"]);
        assert!(report.definitions[1].line().starts_with("a hole"));
        assert_eq!(report.definitions[1].contracts[0].tier, Tier::Arithmetic);
        let summary = report.summary();
        assert_eq!(
            (summary.functions, summary.holes, summary.declarations),
            (0, 1, 1)
        );
        assert_eq!(summary.arithmetic, 1);
    }

    #[test]
    fn nothing_a_report_can_say_is_proved() {
        let grades = [
            Grade::Total,
            Grade::LeftToRunTime,
            Grade::Gradual,
            Grade::NotChecked,
        ];
        for text in grades
            .iter()
            .map(|grade| grade.name())
            .chain(Class::ALL.iter().map(|class| class.name()))
            .chain(ABSENT)
        {
            assert!(
                !text.contains("proved") && !text.contains("proven"),
                "{text}"
            );
        }
    }
}

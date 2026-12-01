//! The obligation report (§11.1, M25): for each definition, what the checker held it
//! to, class by class, at the grade it holds it, and where it left a check to the run.
//!
//! Obligations come in three classes (§11.1):
//!
//! - **Structural**: names, effect rows, capability possession, handlers, the body rules,
//!   stated types, and exhaustiveness, checked by the compiler with no hints. A class is
//!   `total` on a definition when the checker held all of it there; `left to run time`
//!   when it held all of it but the sites listed, each with what holds it when the
//!   program runs; and `gradual` for stated types, held where the checker sees both
//!   sides (ADR-0010). Exhaustiveness is checked since M26 (ADR-0027): a `match` whose
//!   cases the checker cannot list is a site left to run time. Affinity and resources,
//!   shapes, and index bounds are not in the language, and are reported as absent.
//! - **Arithmetic-shallow** and **deep**: a definition's `requires` and `ensures`
//!   clauses, sorted by what could discharge them: a solver for linear arithmetic over
//!   what the clause names, property tests for the rest. There is no solver yet, so no
//!   clause is discharged. Property tests (M27, ADR-0028) run a function on inputs its
//!   `requires` admits and check its `ensures`; their result is the function's, filled
//!   in by the caller that ran them ([`PropertyTest`]), since the checker runs nothing.
//!
//! Nothing here is reported as proved (§11.1's honesty requirement). The sites a class
//! leaves to the run are found where the checker leaves them, not estimated: they are
//! collected as data beside the diagnostics, and none of them is a diagnostic.

use serde::Serialize;
use wyrd_syntax::ast::{BinOp, Expr, FnBody, FnSig, Item, Lit, Module, UnOp};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::{Checked, EffectRow, EffectSource};

/// A check the checker left to the run: in which definition, of which class, where,
/// what was left, and what holds it when the program runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Held {
    /// The definition it is in: a function, by name.
    pub definition: String,
    /// Its class.
    pub class: Class,
    /// Where it is.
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
    /// Every name resolves.
    Names,
    /// Every effect performed is in the function's row.
    Effects,
    /// Every capability used is one the function holds.
    Capabilities,
    /// Every handler arm resumes at most once, and in tail position.
    Handlers,
    /// Assignments only to a `var`, `break` and `continue` only in a loop, and no `return` in
    /// a handler arm.
    Bodies,
    /// Every stated type is held where the checker sees both sides.
    Types,
    /// Every `match` covers its cases, and every pattern can match.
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
            Class::Exhaustiveness => &["W0221", "W0222"],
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
}

impl Grade {
    /// How a report names the grade.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Grade::Total => "total",
            Grade::LeftToRunTime => "left to run time",
            Grade::Gradual => "gradual",
        }
    }
}

/// One class on one definition: its grade, and the sites it left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graded {
    /// The class.
    pub class: Class,
    /// Its grade on the definition.
    pub grade: Grade,
    /// The sites it left to the run, in source order.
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
    /// What could discharge it.
    pub tier: Tier,
    /// Where it is.
    pub span: Span,
}

/// What property tests found of a function's contract (M27), as the caller that ran
/// them reports it. A result about the function at the inputs it was run on, never a
/// proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertyTest {
    /// Its `ensures` held, and it gave back, at `cases` inputs its `requires` admitted.
    Held {
        /// How many inputs it was run on.
        cases: u32,
    },
    /// It failed: at which input, each parameter as a program writes it, and how.
    Failed {
        /// The input, each parameter as a program writes it.
        at: String,
        /// How it failed.
        how: String,
    },
    /// It was not run, and why.
    NotRun {
        /// Why not.
        why: String,
    },
}

/// One definition's obligations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// The definition's name.
    pub name: String,
    /// `fn` for a function with a body, `hole` for one declared `= ???`, and otherwise
    /// what the item is: `struct`, `enum`, `capability`, `trait`.
    pub kind: &'static str,
    /// Where it is.
    pub span: Span,
    /// A function's effect row, and whether it was declared or inferred.
    pub row: Option<(EffectRow, EffectSource)>,
    /// Each structural class, for a function with a body; none otherwise.
    pub classes: Vec<Graded>,
    /// A function's expressions, and how many of them the checker typed.
    pub typed: Option<(usize, usize)>,
    /// The handler arms the definition installs.
    pub handler_arms: usize,
    /// Its `requires` and `ensures` clauses, in source order.
    pub contracts: Vec<Contract>,
    /// What property tests found of its contract, where they were run (M27).
    pub tested: Option<PropertyTest>,
}

impl Definition {
    /// The sites of `class` it left to run time.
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
        let left: usize = [
            Class::Names,
            Class::Effects,
            Class::Capabilities,
            Class::Exhaustiveness,
        ]
        .iter()
        .map(|class| self.held(*class).len())
        .sum();
        let (expressions, typed) = self.typed.unwrap_or((0, 0));
        format!(
            "structural: total{}; types gradual, {typed} of {expressions} expressions \
             typed{}; {}{}",
            except(left),
            not_held(self.held(Class::Types).len()),
            contracts_line(&self.contracts),
            tested_line(self.tested.as_ref())
        )
    }
}

/// What property tests found, as a definition's line ends: nothing where they were not
/// run on it.
fn tested_line(tested: Option<&PropertyTest>) -> String {
    match tested {
        None => String::new(),
        Some(PropertyTest::Held { cases }) => {
            format!(
                "; property-tested: held at {}",
                counted(*cases as usize, "case")
            )
        }
        Some(PropertyTest::Failed { at, .. }) => format!("; property-tested: failed at {at}"),
        Some(PropertyTest::NotRun { why }) => format!("; not property-tested: {why}"),
    }
}

/// A module's obligations, definition by definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Each definition's obligations, in source order.
    pub definitions: Vec<Definition>,
}

/// What a report comes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// Functions with a body: the definitions every structural class is held on.
    pub functions: usize,
    /// Functions declared `= ???`.
    pub holes: usize,
    /// Structs, enums, capabilities, and traits.
    pub declarations: usize,
    /// Sites names, effects, and capabilities left to run time.
    pub left_to_run_time: usize,
    /// Sites where a stated type is not held.
    pub types_not_held: usize,
    /// `match`es whose cases the checker cannot list, left to run time (M26: until
    /// then, every `match` with no catch-all arm).
    pub unchecked_matches: usize,
    /// Expressions in function bodies.
    pub expressions: usize,
    /// Of those, the ones the checker typed.
    pub typed: usize,
    /// Contract clauses, by tier. None is discharged: there is no solver yet.
    pub arithmetic: usize,
    /// Clauses only property tests or a proof could discharge.
    pub deep: usize,
    /// Functions whose contract property tests held, failed, or did not run (M27).
    pub property_held: usize,
    /// Functions whose contract failed a property test.
    pub property_failed: usize,
    /// Functions whose contract property tests did not run.
    pub property_not_run: usize,
    /// The fewest and most cases a held contract was tested at.
    pub held_cases: Option<(u32, u32)>,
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
            match &definition.tested {
                Some(PropertyTest::Held { cases }) => {
                    summary.property_held += 1;
                    summary.held_cases = Some(match summary.held_cases {
                        Some((fewest, most)) => (fewest.min(*cases), most.max(*cases)),
                        None => (*cases, *cases),
                    });
                }
                Some(PropertyTest::Failed { .. }) => summary.property_failed += 1,
                Some(PropertyTest::NotRun { .. }) => summary.property_not_run += 1,
                None => {}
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
             typed{}; {}; {}{}",
            counted(self.functions, "function"),
            except(self.left_to_run_time + self.unchecked_matches),
            self.typed,
            self.expressions,
            not_held(self.types_not_held),
            arithmetic_line(self.arithmetic),
            deep_line(self.deep),
            self.property_line(),
        )
    }

    /// What property tests found, as the summary ends: nothing where none ran.
    fn property_line(&self) -> String {
        if self.property_held + self.property_failed + self.property_not_run == 0 {
            return String::new();
        }
        let held = match (self.property_held, self.held_cases) {
            (0, _) | (_, None) => "0 held".to_string(),
            (held, Some((fewest, most))) if fewest == most => {
                format!("{held} held at {}", counted(fewest as usize, "case"))
            }
            (held, Some((fewest, most))) => format!("{held} held at {fewest} to {most} cases"),
        };
        let not_run = match self.property_not_run {
            0 => String::new(),
            n => format!(", {n} not run"),
        };
        format!(
            "; property tests: {held}, {} failed{not_run}",
            self.property_failed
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

/// What a structural `total` is held except for: the sites left to run time.
fn except(left: usize) -> String {
    if left == 0 {
        String::new()
    } else {
        format!(" except {} left to run time", counted(left, "site"))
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
        format!("deep: {n} stated")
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
            tested: None,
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
            tested: None,
        });
    };
    let mut handler_arms = 0;
    for contract in sig.requires.iter().chain(&sig.ensures) {
        count_arms(contract, &mut handler_arms);
    }
    block.for_each_expr(&mut |expr| count_arms(expr, &mut handler_arms));
    let classes = Class::ALL
        .iter()
        .map(|&class| {
            let held: Vec<Held> = checked
                .held
                .iter()
                .filter(|h| h.definition == name && h.class == class)
                .cloned()
                .collect();
            let grade = match class {
                Class::Types => Grade::Gradual,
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
        tested: None,
    })
}

/// Every handler arm in `expr`.
fn count_arms(expr: &Expr, handler_arms: &mut usize) {
    if let Expr::Handle { arms, .. } = expr {
        *handler_arms += arms.len();
    }
    expr.for_each_child(&mut |child| count_arms(child, handler_arms));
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
        // A `match` on an imported enum's cases: the checker cannot list them.
        let site = one_site(
            "module m\nuse core.{Level}\nfn f(o) {\n    match o {\n        Level.Low -> 1,\n        Level.High -> 2,\n    }\n}\n",
            Class::Exhaustiveness,
            "match o",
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
        // A `match` whose arms cover every case is total, catch-all or not.
        for arms in [
            "Some(x) -> x,\n        other -> 0,",
            "Some(x) -> x,\n        None -> 0,",
        ] {
            let report = reported(&format!(
                "module m\nfn f(o) {{\n    match o {{\n        {arms}\n    }}\n}}\n"
            ));
            let f = &report.definitions[0];
            assert!(f.held(Class::Exhaustiveness).is_empty(), "{arms}");
            let graded = f.classes.iter().find(|g| g.class == Class::Exhaustiveness);
            assert_eq!(graded.map(|g| g.grade), Some(Grade::Total), "{arms}");
        }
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
        let grades = [Grade::Total, Grade::LeftToRunTime, Grade::Gradual];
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

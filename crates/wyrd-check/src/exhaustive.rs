//! Exhaustiveness (§9.1, ADR-0027): whether a `match` covers every value it can be given,
//! and whether each of its patterns can match at all.
//!
//! The cases of what is matched come from its type where the checker knows it — an enum
//! the module declares, `Option`, `Result`, `Bool`, `()` — and from the arms' own
//! patterns where it does not: `Risk.High` says a `Risk` is matched, `Some(x)` an
//! `Option`. A number, text, a record, or a list has no cases a pattern can name, so only
//! a catch-all covers one. Nested patterns are held the same way, `Some(Risk.High)` case
//! by case: the arms are specialised by each case in turn, and what no arm covers is
//! listed (Maranget, "Warnings for pattern matching", 2007).
//!
//! A `match` whose cases the checker cannot list is left to the run, which stops with
//! `W3008` when no arm matches, and the obligation report names it: one whose patterns
//! name a case nothing in the module declares (an imported enum's), a case more than one
//! of its enums has, or cases of more than one type.

use wyrd_syntax::ast::{Arm, Ident, Lit, Path, Pattern};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::format::format_pattern;
use wyrd_syntax::Span;

use crate::body::is_binding_name;
use crate::names::closest;
use crate::ty::Ty;

/// The most missing cases a repair adds one by one. Past it, one catch-all arm stands
/// for them.
pub(crate) const LISTED: usize = 12;

/// Why the checker cannot list a `match`'s cases.
const UNDECLARED: &str = "its patterns name a case nothing in this module declares";
const AMBIGUOUS: &str = "its patterns name a case, unqualified, that more than one enum here has";
const MIXED: &str = "its patterns name cases of more than one type";

/// What the module declares that a pattern can name.
pub(crate) trait Declared {
    /// The variants of the enum `name`, each with its payload's types, where the module
    /// declares one by that name.
    fn variants(&self, name: &str) -> Option<Vec<(String, Vec<Ty>)>>;
    /// The enums the module declares that have a variant called `variant`.
    fn owners(&self, variant: &str) -> Vec<String>;
}

/// What the checker finds of one `match`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Every value it can be given is covered.
    Covered,
    /// What no arm covers, each as a pattern writes it, in the order of the cases: as
    /// many as a repair lists and one more, where there are more.
    Missing {
        cases: Vec<String>,
        /// What is matched, as a message names it: "`Risk`", "an `Option`", "an `Int`".
        of: Option<String>,
    },
    /// A pattern that can never match what the `match` is given.
    Never(Never),
    /// The checker cannot list the cases, and why.
    Undecided(&'static str),
}

/// A pattern that can never match.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Never {
    /// The arm it is in, by position.
    pub arm: usize,
    pub code: &'static str,
    pub message: String,
    /// The pattern, or the part of it that names no case.
    pub span: Span,
    pub fix: NeverFix,
}

/// The repair of a pattern that never matches.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NeverFix {
    /// Write `to` over `span`: the nearest case's name, or the pattern with the number
    /// of values its case holds.
    Replace {
        description: String,
        span: Span,
        to: String,
    },
    /// Delete the arm. It never runs, so the program does what it did without it.
    Delete,
}

/// Whether a `match` with these `arms`, given a value of type `against`, covers every
/// value it can be given, and whether each of its patterns can match.
pub(crate) fn check(against: &Ty, arms: &[Arm], declared: &dyn Declared) -> Verdict {
    let mut checker = Checker {
        declared,
        never: None,
        read: false,
        of: None,
    };
    let rows: Vec<Row<'_>> = arms
        .iter()
        .enumerate()
        .map(|(arm, written)| Row {
            cells: vec![Some(&written.pattern)],
            arm,
        })
        .collect();
    let found = checker.missing(&rows, std::slice::from_ref(against));
    if let Some(never) = checker.never {
        return Verdict::Never(never);
    }
    match found {
        Err(why) => Verdict::Undecided(why),
        Ok(missing) if missing.is_empty() => Verdict::Covered,
        Ok(missing) => Verdict::Missing {
            cases: missing
                .into_iter()
                .filter_map(|values| values.into_iter().next())
                .collect(),
            of: checker.of,
        },
    }
}

/// A case of a type, as a pattern names it.
struct Case {
    /// The name a pattern gives it: `High`, `Some`, `true`, `()`.
    name: String,
    /// How a repair writes it: `Risk.High`, `Some`, `true`, `()`.
    written: String,
    /// The types of the values it holds.
    holds: Vec<Ty>,
}

fn case(name: &str, holds: Vec<Ty>) -> Case {
    Case {
        name: name.to_string(),
        written: name.to_string(),
        holds,
    }
}

/// What a column of patterns is matched against.
enum Column {
    /// A type whose values fall into finitely many cases.
    Cases {
        /// What a qualified pattern writes before a case: `Risk`, `Option`; none for
        /// `Bool` and `()`.
        owner: Option<String>,
        /// How a message names the type: "`Risk`", "an `Option`".
        described: String,
        cases: Vec<Case>,
    },
    /// A type with no cases a pattern can name: only a catch-all covers its values. How a
    /// message names it, where it is known.
    Open(Option<String>),
}

impl Column {
    fn cases(owner: Option<&str>, described: &str, cases: Vec<Case>) -> Column {
        Column::Cases {
            owner: owner.map(str::to_string),
            described: described.to_string(),
            cases,
        }
    }

    fn described(&self) -> Option<String> {
        match self {
            Column::Cases { described, .. } => Some(described.clone()),
            Column::Open(described) => described.clone(),
        }
    }
}

/// How one pattern stands against its column.
enum Head<'p> {
    /// `_`, or a name it binds: every value.
    Any,
    /// A case, by its place among the column's cases, with the patterns for its values.
    Case(usize, &'p [Pattern]),
    /// A literal of a type with no cases: that one value.
    Literal,
    /// Nothing of the column's type.
    Nothing,
}

/// The type a qualified case is checked against: its owner's name, how a message
/// names it, and its cases.
struct Whose<'c> {
    owner: Option<&'c str>,
    described: &'c str,
    cases: &'c [Case],
}

/// One arm's patterns still to match, a column each: `None` where a catch-all stands.
struct Row<'p> {
    cells: Vec<Option<&'p Pattern>>,
    arm: usize,
}

struct Checker<'d> {
    declared: &'d dyn Declared,
    /// The first pattern found that never matches.
    never: Option<Never>,
    /// Whether the `match`'s own column has been read.
    read: bool,
    /// What the `match` is given, as a message names it, where it can.
    of: Option<String>,
}

impl Checker<'_> {
    /// The values `rows` leave uncovered, a pattern for each column of `tys`: as many as
    /// a repair lists and one more, where there are more. Or why the checker cannot tell.
    fn missing<'p>(
        &mut self,
        rows: &[Row<'p>],
        tys: &[Ty],
    ) -> Result<Vec<Vec<String>>, &'static str> {
        let Some((ty, rest)) = tys.split_first() else {
            // No column left: a row that reaches here covers what is left.
            return Ok(if rows.is_empty() {
                vec![Vec::new()]
            } else {
                Vec::new()
            });
        };
        let heads: Vec<&Pattern> = rows.iter().filter_map(|row| row.cells[0]).collect();
        let column = self.column(ty, &heads)?;
        if !self.read {
            self.read = true;
            self.of = column.described();
        }
        let classified: Vec<Head<'p>> = rows
            .iter()
            .map(|row| match row.cells[0] {
                None => Head::Any,
                Some(pattern) => self.head(pattern, &column, row.arm),
            })
            .collect();
        // The rows a catch-all heads, with that column gone: all that covers a value no
        // pattern in the column names.
        let default: Vec<Row<'p>> = rows
            .iter()
            .zip(&classified)
            .filter(|(_, head)| matches!(head, Head::Any))
            .map(|(row, _)| Row {
                cells: row.cells[1..].to_vec(),
                arm: row.arm,
            })
            .collect();
        let Column::Cases { cases, .. } = &column else {
            return Ok(self
                .missing(&default, rest)?
                .into_iter()
                .map(|values| before("_".to_string(), values))
                .collect());
        };
        let mut out = Vec::new();
        let mut uncovered: Option<Vec<Vec<String>>> = None;
        for (index, case) in cases.iter().enumerate() {
            let holds = case.holds.len();
            let named = classified
                .iter()
                .any(|head| matches!(head, Head::Case(i, _) if *i == index));
            if named {
                // What is missing inside the case: the rows that name it, by its values,
                // and the catch-alls, by a catch-all for each value.
                let specialised: Vec<Row<'p>> = rows
                    .iter()
                    .zip(&classified)
                    .filter_map(|(row, head)| {
                        let values: Vec<Option<&'p Pattern>> = match head {
                            Head::Case(i, values) if *i == index => {
                                values.iter().map(Some).collect()
                            }
                            Head::Any => vec![None; holds],
                            _ => return None,
                        };
                        Some(Row {
                            cells: values
                                .into_iter()
                                .chain(row.cells[1..].iter().copied())
                                .collect(),
                            arm: row.arm,
                        })
                    })
                    .collect();
                let tys: Vec<Ty> = case.holds.iter().chain(rest).cloned().collect();
                for values in self.missing(&specialised, &tys)? {
                    let (inside, after) = values.split_at(holds);
                    out.push(before(written(case, inside), after.to_vec()));
                }
            } else {
                // A case no pattern names: only the catch-alls cover it.
                if uncovered.is_none() {
                    uncovered = Some(self.missing(&default, rest)?);
                }
                let inside = vec!["_".to_string(); holds];
                for values in uncovered.iter().flatten() {
                    out.push(before(written(case, &inside), values.clone()));
                }
            }
            if out.len() > LISTED {
                break;
            }
        }
        out.truncate(LISTED + 1);
        Ok(out)
    }

    /// What a column's patterns are matched against: its type where that is known, and
    /// otherwise the type its patterns name.
    fn column(&self, ty: &Ty, heads: &[&Pattern]) -> Result<Column, &'static str> {
        Ok(match ty {
            Ty::Unknown | Ty::Never => {
                return match self.named(heads)? {
                    // Nothing named, or a literal, which says only that a number or text
                    // is matched.
                    None | Some(Ty::Int | Ty::Float | Ty::Str) => Ok(Column::Open(None)),
                    Some(named) => self.column(&named, &[]),
                };
            }
            Ty::Bool => Column::cases(
                None,
                "a `Bool`",
                vec![case("true", Vec::new()), case("false", Vec::new())],
            ),
            Ty::Unit => Column::cases(None, "`()`", vec![case("()", Vec::new())]),
            Ty::Option(inner) => Column::cases(
                Some("Option"),
                "an `Option`",
                vec![
                    case("Some", vec![(**inner).clone()]),
                    case("None", Vec::new()),
                ],
            ),
            Ty::Result(ok, err) => Column::cases(
                Some("Result"),
                "a `Result`",
                vec![
                    case("Ok", vec![(**ok).clone()]),
                    case("Err", vec![(**err).clone()]),
                ],
            ),
            Ty::Enum(name) => {
                let variants = self.declared.variants(name).ok_or(UNDECLARED)?;
                Column::Cases {
                    owner: Some(name.clone()),
                    described: format!("`{name}`"),
                    cases: variants
                        .into_iter()
                        .map(|(variant, holds)| Case {
                            written: format!("{name}.{variant}"),
                            name: variant,
                            holds,
                        })
                        .collect(),
                }
            }
            other => Column::Open(Some(other.described())),
        })
    }

    /// The type a column's patterns name, when what it matches is not known: the enum,
    /// `Option`, `Result`, or `Bool` its cases belong to, or a literal's type.
    fn named(&self, heads: &[&Pattern]) -> Result<Option<Ty>, &'static str> {
        let mut found: Option<Ty> = None;
        for head in heads {
            let ty = match head {
                Pattern::Wildcard { .. } => continue,
                Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => continue,
                Pattern::Lit { value, .. } => match value {
                    Lit::Bool { .. } => Ty::Bool,
                    Lit::Unit => Ty::Unit,
                    Lit::Int { .. } => Ty::Int,
                    Lit::Float { .. } => Ty::Float,
                    Lit::Str { .. } => Ty::Str,
                },
                Pattern::Ident { ident, .. } => self.owner(None, &ident.text)?,
                Pattern::Ctor { path, .. } => {
                    let (qualifier, name) = parts(path);
                    self.owner(qualifier.map(|q| q.text.as_str()), &name.text)?
                }
            };
            match &found {
                Some(seen) if !same_type(seen, &ty) => return Err(MIXED),
                Some(_) => {}
                None => found = Some(ty),
            }
        }
        Ok(found)
    }

    /// The type a case belongs to, by its name and the qualifier written before it.
    fn owner(&self, qualifier: Option<&str>, name: &str) -> Result<Ty, &'static str> {
        match (qualifier, name) {
            (Some(owner), _) if self.declared.variants(owner).is_some() => {
                Ok(Ty::Enum(owner.to_string()))
            }
            (None | Some("Option"), "Some" | "None") => Ok(Ty::option(Ty::Unknown)),
            (None | Some("Result"), "Ok" | "Err") => Ok(Ty::result(Ty::Unknown, Ty::Unknown)),
            (Some(_), _) => Err(UNDECLARED),
            (None, _) => match self.declared.owners(name).as_slice() {
                [owner] => Ok(Ty::Enum(owner.clone())),
                [] => Err(UNDECLARED),
                _ => Err(AMBIGUOUS),
            },
        }
    }

    /// How `pattern` stands against `column`, noting one that can never match.
    fn head<'p>(&mut self, pattern: &'p Pattern, column: &Column, arm: usize) -> Head<'p> {
        match pattern {
            Pattern::Wildcard { .. } => Head::Any,
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => Head::Any,
            Pattern::Lit { value, .. } => {
                let Column::Cases { cases, .. } = column else {
                    return Head::Literal;
                };
                let name = match value {
                    Lit::Bool { value } => value.to_string(),
                    Lit::Unit => "()".to_string(),
                    // A number or text never matches a value with cases.
                    _ => return Head::Nothing,
                };
                cases
                    .iter()
                    .position(|case| case.name == name)
                    .map_or(Head::Nothing, |index| Head::Case(index, &[]))
            }
            Pattern::Ident { ident, .. } => self.case(pattern, None, ident, &[], column, arm),
            Pattern::Ctor { path, args, .. } => {
                let (qualifier, name) = parts(path);
                self.case(pattern, qualifier, name, args, column, arm)
            }
        }
    }

    /// A pattern that names a case: that case, or nothing — noted, with its repair —
    /// where the column's type has no such case or the case holds another number of
    /// values.
    fn case<'p>(
        &mut self,
        pattern: &'p Pattern,
        qualifier: Option<&Ident>,
        name: &Ident,
        values: &'p [Pattern],
        column: &Column,
        arm: usize,
    ) -> Head<'p> {
        let as_written = format_pattern(pattern);
        let Column::Cases {
            owner,
            described,
            cases,
        } = column
        else {
            let of = column
                .described()
                .unwrap_or_else(|| "what this `match` is given".to_string());
            let message = format!(
                "`{as_written}` names a case, and {of} has none a pattern can name: only `_` \
                 or a name covers it, so this arm never runs"
            );
            self.note(
                arm,
                codes::PATTERN_NEVER_MATCHES,
                message,
                pattern.span(),
                NeverFix::Delete,
            );
            return Head::Nothing;
        };
        if let Some(qualifier) = qualifier {
            let whose = Whose {
                owner: owner.as_deref(),
                described,
                cases,
            };
            if self.misqualified(pattern, qualifier, name, &whose, arm) {
                return Head::Nothing;
            }
        }
        let Some(index) = cases.iter().position(|case| case.name == name.text) else {
            let written: Vec<&str> = cases.iter().map(|case| case.written.as_str()).collect();
            let message = format!(
                "`{}` is not a case of {described}, whose cases are {}, so this arm never runs",
                name.text,
                listed(&written)
            );
            let fix = renamed(
                name,
                closest(&name.text, cases.iter().map(|case| case.name.as_str())),
            );
            self.note(arm, codes::PATTERN_NEVER_MATCHES, message, name.span, fix);
            return Head::Nothing;
        };
        if values.len() != cases[index].holds.len() {
            self.wrong_count(pattern, qualifier, name, values, &cases[index], arm);
            return Head::Nothing;
        }
        Head::Case(index, values)
    }

    /// A qualified case that names an enum without it (`Risk.Hgh`, `W0209`, as in an
    /// expression), or a case of another type than the one matched (`Color.Red` where a
    /// `Risk` is): noted, with its repair. Whether it was either.
    fn misqualified(
        &mut self,
        pattern: &Pattern,
        qualifier: &Ident,
        name: &Ident,
        whose: &Whose<'_>,
        arm: usize,
    ) -> bool {
        if let Some(variants) = self.declared.variants(&qualifier.text) {
            if !variants.iter().any(|(variant, _)| *variant == name.text) {
                let theirs: Vec<&str> = variants
                    .iter()
                    .map(|(variant, _)| variant.as_str())
                    .collect();
                let message = format!(
                    "`{}` has no variant `{}`; it has {}",
                    qualifier.text,
                    name.text,
                    listed(&theirs)
                );
                let fix = renamed(name, closest(&name.text, theirs.iter().copied()));
                self.note(arm, codes::UNKNOWN_MEMBER, message, name.span, fix);
                return true;
            }
        }
        if whose.owner == Some(qualifier.text.as_str()) {
            return false;
        }
        let described = whose.described;
        let message = format!(
            "`{}` is a case of `{}`, and this `match` is given {described}, so this arm \
             never runs",
            format_pattern(pattern),
            qualifier.text
        );
        let fix = match whose.cases.iter().find(|case| case.name == name.text) {
            Some(case) => NeverFix::Replace {
                description: format!("name the case of {described}: `{}`", case.written),
                span: Span::new(qualifier.span.start as usize, name.span.end as usize),
                to: case.written.clone(),
            },
            None => NeverFix::Delete,
        };
        self.note(
            arm,
            codes::PATTERN_NEVER_MATCHES,
            message,
            pattern.span(),
            fix,
        );
        true
    }

    /// A case given another number of values than it holds: noted, with the pattern
    /// rewritten to match the values it holds.
    fn wrong_count(
        &mut self,
        pattern: &Pattern,
        qualifier: Option<&Ident>,
        name: &Ident,
        values: &[Pattern],
        case: &Case,
        arm: usize,
    ) {
        let holds = case.holds.len();
        let path = match qualifier {
            Some(qualifier) => format!("{}.{}", qualifier.text, name.text),
            None => name.text.clone(),
        };
        let mut inside: Vec<String> = values.iter().take(holds).map(format_pattern).collect();
        inside.resize(holds, "_".to_string());
        let to = if holds == 0 {
            path
        } else {
            format!("{path}({})", inside.join(", "))
        };
        let message = format!(
            "`{}` holds {}, and `{}` matches {}, so this arm never runs",
            case.written,
            counted(holds),
            format_pattern(pattern),
            counted(values.len())
        );
        let fix = NeverFix::Replace {
            description: format!("match the values it holds: `{to}`"),
            span: pattern.span(),
            to,
        };
        self.note(
            arm,
            codes::PATTERN_NEVER_MATCHES,
            message,
            pattern.span(),
            fix,
        );
    }

    /// Note a pattern that never matches: the first in the source is the one reported.
    fn note(&mut self, arm: usize, code: &'static str, message: String, span: Span, fix: NeverFix) {
        if self
            .never
            .as_ref()
            .is_some_and(|never| never.span.start <= span.start)
        {
            return;
        }
        self.never = Some(Never {
            arm,
            code,
            message,
            span,
            fix,
        });
    }
}

/// A pattern path's qualifier and the case it names: `Risk.High` is `Risk` and `High`.
/// A longer path is read as the run reads it, by its last name alone.
fn parts(path: &Path) -> (Option<&Ident>, &Ident) {
    match path.segments.as_slice() {
        [qualifier, name] => (Some(qualifier), name),
        segments => (None, segments.last().expect("a path has a segment")),
    }
}

/// Whether two types a column's patterns name are one type: `Some` and `None` name an
/// `Option` whatever it holds.
fn same_type(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Option(_), Ty::Option(_)) | (Ty::Result(..), Ty::Result(..)) => true,
        _ => a == b,
    }
}

/// A case written with what it holds: `Risk.High`, `Some(_)`, `Ok(Risk.Low)`.
fn written(case: &Case, inside: &[String]) -> String {
    if inside.is_empty() {
        case.written.clone()
    } else {
        format!("{}({})", case.written, inside.join(", "))
    }
}

fn before(first: String, rest: Vec<String>) -> Vec<String> {
    let mut values = Vec::with_capacity(rest.len() + 1);
    values.push(first);
    values.extend(rest);
    values
}

/// The repair of a name that names no case: the nearest case, or — where none is near
/// — the arm deleted.
fn renamed(name: &Ident, near: Option<&str>) -> NeverFix {
    match near {
        Some(near) => NeverFix::Replace {
            description: format!("replace `{}` with `{near}`", name.text),
            span: name.span,
            to: near.to_string(),
        },
        None => NeverFix::Delete,
    }
}

fn listed(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn counted(n: usize) -> String {
    match n {
        0 => "no value".to_string(),
        1 => "1 value".to_string(),
        n => format!("{n} values"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_syntax::ast::{Expr, FnBody, Item};
    use wyrd_syntax::parse;

    /// `Risk { Low, High, Severe }`, `Shape { Circle(Int), Square(Int) }`, and
    /// `Grid { At(Risk, Risk, Risk) }`.
    struct Module;

    impl Declared for Module {
        fn variants(&self, name: &str) -> Option<Vec<(String, Vec<Ty>)>> {
            match name {
                "Risk" => Some(
                    ["Low", "High", "Severe"]
                        .iter()
                        .map(|v| ((*v).to_string(), Vec::new()))
                        .collect(),
                ),
                "Shape" => Some(vec![
                    ("Circle".to_string(), vec![Ty::Int]),
                    ("Square".to_string(), vec![Ty::Int]),
                ]),
                "Grid" => Some(vec![(
                    "At".to_string(),
                    vec![Ty::Enum("Risk".to_string()); 3],
                )]),
                _ => None,
            }
        }

        fn owners(&self, variant: &str) -> Vec<String> {
            ["Risk", "Shape", "Grid"]
                .iter()
                .filter(|owner| {
                    self.variants(owner)
                        .is_some_and(|vs| vs.iter().any(|(v, _)| v == variant))
                })
                .map(|owner| (*owner).to_string())
                .collect()
        }
    }

    /// The verdict on the one `match` in `body`, given a value of type `against`.
    fn verdict(against: &Ty, body: &str) -> Verdict {
        let source = format!("module m\nfn f(x) {{\n    {body}\n}}\n");
        let parsed = parse(&source);
        assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
        let Item::Fn {
            body: FnBody::Block { block },
            ..
        } = &parsed.module.items[0]
        else {
            panic!("a function");
        };
        let Some(Expr::Match { arms, .. }) = block.tail.as_deref() else {
            panic!("a match");
        };
        check(against, arms, &Module)
    }

    fn missing(cases: &[&str], of: &str) -> Verdict {
        Verdict::Missing {
            cases: cases.iter().map(|c| (*c).to_string()).collect(),
            of: Some(of.to_string()),
        }
    }

    #[test]
    fn every_case_named_or_a_catch_all_covers() {
        let risk = Ty::Enum("Risk".to_string());
        let all = "match x { Risk.Low -> 1, Risk.High -> 2, Risk.Severe -> 3 }";
        assert_eq!(verdict(&risk, all), Verdict::Covered);
        assert_eq!(
            verdict(&risk, "match x { Risk.Low -> 1, _ -> 2 }"),
            Verdict::Covered
        );
        assert_eq!(verdict(&risk, "match x { r -> 1 }"), Verdict::Covered);
        // Unqualified, as the run matches them.
        assert_eq!(
            verdict(&risk, "match x { Low -> 1, High -> 2, Severe -> 3 }"),
            Verdict::Covered
        );
        assert_eq!(
            verdict(&Ty::Bool, "match x { true -> 1, false -> 2 }"),
            Verdict::Covered
        );
    }

    #[test]
    fn a_case_no_arm_covers_is_missing() {
        let risk = Ty::Enum("Risk".to_string());
        assert_eq!(
            verdict(&risk, "match x { Risk.Low -> 1, Risk.High -> 2 }"),
            missing(&["Risk.Severe"], "`Risk`")
        );
        assert_eq!(
            verdict(&Ty::option(Ty::Int), "match x { Some(n) -> n }"),
            missing(&["None"], "an `Option`")
        );
        assert_eq!(
            verdict(&Ty::Bool, "match x { true -> 1 }"),
            missing(&["false"], "a `Bool`")
        );
        // A number has no cases: only a catch-all covers it.
        assert_eq!(
            verdict(&Ty::Int, "match x { 1 -> 1, 2 -> 2 }"),
            missing(&["_"], "an `Int`")
        );
    }

    #[test]
    fn cases_are_read_from_the_patterns_where_the_type_is_unknown() {
        assert_eq!(
            verdict(&Ty::Unknown, "match x { Risk.Low -> 1 }"),
            missing(&["Risk.High", "Risk.Severe"], "`Risk`")
        );
        assert_eq!(
            verdict(&Ty::Unknown, "match x { Ok(v) -> v }"),
            missing(&["Err(_)"], "a `Result`")
        );
        assert_eq!(
            verdict(&Ty::Unknown, "match x { Some(v) -> v, None -> 0 }"),
            Verdict::Covered
        );
        // Literals of an unknown type: only a catch-all covers what they do not name.
        assert_eq!(
            verdict(&Ty::Unknown, "match x { \"a\" -> 1 }"),
            Verdict::Missing {
                cases: vec!["_".to_string()],
                of: None
            }
        );
    }

    #[test]
    fn nested_patterns_are_held_case_by_case() {
        let held = Ty::option(Ty::Enum("Risk".to_string()));
        assert_eq!(
            verdict(&held, "match x { Some(Risk.Low) -> 1, None -> 0 }"),
            missing(&["Some(Risk.High)", "Some(Risk.Severe)"], "an `Option`")
        );
        assert_eq!(
            verdict(
                &held,
                "match x { Some(Risk.Low) -> 1, Some(_) -> 2, None -> 0 }"
            ),
            Verdict::Covered
        );
        // A case named, and another not: both are reported at once.
        assert_eq!(
            verdict(&held, "match x { Some(Risk.Low) -> 1 }"),
            missing(
                &["Some(Risk.High)", "Some(Risk.Severe)", "None"],
                "an `Option`"
            )
        );
        let shape = Ty::Enum("Shape".to_string());
        assert_eq!(
            verdict(&shape, "match x { Shape.Circle(r) -> r }"),
            missing(&["Shape.Square(_)"], "`Shape`")
        );
    }

    #[test]
    fn what_the_checker_cannot_list_is_left_to_the_run() {
        // An imported enum's cases.
        assert_eq!(
            verdict(&Ty::Unknown, "match x { core.Level.High -> 1, Calm -> 2 }"),
            Verdict::Undecided(UNDECLARED)
        );
        assert_eq!(
            verdict(&Ty::Unknown, "match x { Level.High -> 1 }"),
            Verdict::Undecided(UNDECLARED)
        );
        // Cases of two types.
        assert_eq!(
            verdict(&Ty::Unknown, "match x { Some(v) -> v, Ok(v) -> v }"),
            Verdict::Undecided(MIXED)
        );
    }

    #[test]
    fn a_pattern_that_never_matches_is_named_with_its_repair() {
        let risk = Ty::Enum("Risk".to_string());
        let Verdict::Never(never) =
            verdict(&risk, "match x { Risk.Low -> 1, Risk.Hgh -> 2, _ -> 3 }")
        else {
            panic!("a pattern that never matches");
        };
        assert_eq!(never.code, codes::UNKNOWN_MEMBER);
        assert_eq!(never.arm, 1);
        assert!(matches!(never.fix, NeverFix::Replace { ref to, .. } if to == "High"));

        let Verdict::Never(never) = verdict(&risk, "match x { Hgh -> 1, _ -> 2 }") else {
            panic!("a case `Risk` does not have");
        };
        assert_eq!(never.code, codes::PATTERN_NEVER_MATCHES);
        assert!(matches!(never.fix, NeverFix::Replace { ref to, .. } if to == "High"));

        // A case of another type, with no case of this one by its name: deleted.
        let Verdict::Never(never) = verdict(&Ty::option(Ty::Int), "match x { Ok(v) -> v, _ -> 0 }")
        else {
            panic!("a case of a `Result`");
        };
        assert_eq!(never.code, codes::PATTERN_NEVER_MATCHES);
        assert_eq!(never.fix, NeverFix::Delete);

        // The wrong number of values: given the right number.
        let shape = Ty::Enum("Shape".to_string());
        let Verdict::Never(never) = verdict(&shape, "match x { Shape.Circle -> 1, _ -> 2 }") else {
            panic!("a case given no value");
        };
        assert!(matches!(never.fix, NeverFix::Replace { ref to, .. } if to == "Shape.Circle(_)"));

        // A case where only a catch-all covers what is matched.
        let Verdict::Never(never) = verdict(&Ty::Int, "match x { Some(v) -> v, _ -> 0 }") else {
            panic!("a case of an `Int`");
        };
        assert_eq!(never.fix, NeverFix::Delete);
    }

    #[test]
    fn past_the_limit_the_listing_stops() {
        // 26 of the 27 cells are missing: the listing stops one past what a repair adds.
        let grid = Ty::Enum("Grid".to_string());
        let Verdict::Missing { cases, .. } = verdict(
            &grid,
            "match x { Grid.At(Risk.Low, Risk.Low, Risk.Low) -> 1 }",
        ) else {
            panic!("missing cases");
        };
        assert_eq!(cases.len(), LISTED + 1, "{cases:?}");
        assert_eq!(cases[0], "Grid.At(Risk.Low, Risk.Low, Risk.High)");
    }
}

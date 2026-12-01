//! A plan, made a routine: the tool library, the plan, and the entry point Reeve writes,
//! as one module, checked before anything runs.
//!
//! A plan is one function, `plan`, whose parameters are the capabilities it uses. Reeve
//! writes `main`, which holds the `Net` the library's handler answers every operation
//! with and hands `plan` only what `plan` asked for; the plan never sees the `Net`.

use std::fmt::Write as _;

use wyrd_syntax::ast::{FnBody, Item, Type};
use wyrd_syntax::{definition_hash, parse};

/// Reeve's tool library: the capabilities a plan may hold, and the handler that is the
/// only place a request to GitHub is made.
pub const LIBRARY: &str = include_str!("../wyrd/github.wy");

/// One parameter of `plan`: what it is called, and the capability it holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Parameter {
    /// The parameter's name.
    pub name: String,
    /// The capability it holds.
    pub capability: String,
}

/// A checked routine.
#[derive(Clone, Debug)]
pub struct Routine {
    /// The library, the plan, and `main`, as one module.
    pub source: String,
    /// What `plan` takes, in order.
    pub parameters: Vec<Parameter>,
    /// The effects `plan` performs, as the checker infers them.
    pub effects: Vec<String>,
    /// The routine's identity: a hash over the hashes of every definition in it, so
    /// that any change to any of them, by anyone, is a different routine.
    pub hash: String,
}

/// The capabilities a plan may take: the library's, and a `Model`.
#[must_use]
pub fn capabilities() -> Vec<String> {
    let parsed = parse(LIBRARY);
    let mut names: Vec<String> = parsed
        .module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Capability { name, .. } => Some(name.text.clone()),
            _ => None,
        })
        .collect();
    names.push("Model".to_string());
    names
}

/// The entry point Reeve writes for a plan taking `parameters`.
fn entry_point(parameters: &[Parameter]) -> String {
    let mut held = String::new();
    for parameter in parameters {
        let _ = write!(held, ", {}: {}", parameter.name, parameter.capability);
    }
    let passed: Vec<&str> = parameters.iter().map(|p| p.name.as_str()).collect();
    format!(
        "// --- The entry point Reeve writes ---------------------------------------------\n\n\
         fn main(net: Net{held}) -> Result {{\n    \
             let api = env.get(\"REEVE_API\").unwrap_or(\"https://api.github.com\")\n    \
             github(net, api, fn() {{ plan({}) }})\n\
         }}\n",
        passed.join(", ")
    )
}

/// The routine as the person frames it before a plan's author fills it in: the library,
/// the entry point, and `plan` declared with its signature but not written — a hole
/// (§6.6). Admitted first, it is the person's; the plan admitted over it is its author's.
///
/// # Errors
///
/// What is wrong with the plan's shape.
pub fn frame(plan: &str) -> Result<String, Vec<String>> {
    let parameters = parameters_of(plan)?;
    let parsed = parse(&format!("module reeve\n{plan}"));
    let hole = parsed.module.items.iter().find_map(|item| match item {
        Item::Fn { sig, span, .. } if sig.name.text == "plan" => Some(Item::Fn {
            sig: sig.clone(),
            body: FnBody::Hole { span: *span },
            span: *span,
        }),
        _ => None,
    });
    let Some(hole) = hole else {
        return Err(vec!["there is no function `plan`".to_string()]);
    };
    Ok(format!(
        "{LIBRARY}\n{}\n\n{}",
        wyrd_syntax::format_item(&hole, 0).trim_end(),
        entry_point(&parameters)
    ))
}

/// What a plan's parameters are, or what is wrong with them.
fn parameters_of(plan: &str) -> Result<Vec<Parameter>, Vec<String>> {
    let parsed = parse(&format!("{LIBRARY}\n{plan}"));
    let allowed = capabilities();
    let Some(sig) = parsed.module.items.iter().find_map(|item| match item {
        Item::Fn { sig, body, .. }
            if sig.name.text == "plan" && !matches!(body, FnBody::Signature) =>
        {
            Some(sig)
        }
        _ => None,
    }) else {
        return Err(vec!["there is no function `plan`".to_string()]);
    };
    let mut parameters = Vec::new();
    let mut problems = Vec::new();
    for param in &sig.params {
        let capability = match &param.ty {
            Some(Type::Named { path, args, .. }) if args.is_empty() => path.dotted(),
            _ => String::new(),
        };
        if !allowed.contains(&capability) {
            problems.push(format!(
                "`plan`'s parameter `{}` is not a capability a plan may hold; it may hold: {}",
                param.name.text,
                allowed.join(", ")
            ));
        } else if param.name.text == "net" {
            problems.push(
                "a plan's parameter may not be called `net`: that is the entry point's".to_string(),
            );
        } else {
            parameters.push(Parameter {
                name: param.name.text.clone(),
                capability,
            });
        }
    }
    if problems.is_empty() {
        Ok(parameters)
    } else {
        Err(problems)
    }
}

/// Assemble `plan` into a routine and check it: every rejection is returned as
/// `code: message`, each with its repair where it has one.
///
/// # Errors
///
/// The checker's diagnostics, or what is wrong with the plan's shape.
pub fn assemble(plan: &str) -> Result<Routine, Vec<String>> {
    if parse(plan)
        .module
        .items
        .iter()
        .any(|item| matches!(item, Item::Fn { sig, .. } if sig.name.text == "main"))
    {
        return Err(vec![
            "a plan does not write `main`: Reeve writes the entry point".to_string(),
        ]);
    }
    let parameters = parameters_of(plan)?;
    let source = format!(
        "{LIBRARY}\n{}\n\n{}",
        plan.trim_end(),
        entry_point(&parameters)
    );
    let parsed = parse(&source);
    let checked = wyrd_check::check_module(&parsed.module);
    let mut problems: Vec<String> = parsed
        .diagnostics
        .iter()
        .chain(&checked.diagnostics)
        .map(|d| match &d.repair {
            Some(repair) => format!("{}: {} (repair: {})", d.code, d.message, repair.description),
            None => format!("{}: {}", d.code, d.message),
        })
        .collect();
    problems.dedup();
    if !problems.is_empty() {
        return Err(problems);
    }
    let effects = checked
        .effects_of("plan")
        .map(wyrd_check::EffectRow::to_vec)
        .unwrap_or_default();
    let mut hashes: Vec<String> = parsed
        .module
        .items
        .iter()
        .map(|item| definition_hash(item).to_string())
        .collect();
    hashes.sort_unstable();
    let hash = blake3::hash(hashes.join("\n").as_bytes())
        .to_hex()
        .to_string();
    Ok(Routine {
        source,
        parameters,
        effects,
        hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: &str = "fn plan(issues: Issues, labels: Labels) -> Result uses { io.net } {\n    \
        for issue in issues.list(\"a/b\", \"open\")? {\n        \
            labels.add(\"a/b\", issue.get_or(\"number\", 0), \"bug\")?\n    \
        }\n    \
        Ok(\"done\")\n\
    }";

    #[test]
    fn a_plan_is_assembled_with_the_library_and_an_entry_point_and_checked() {
        let routine = assemble(LABEL).expect("it checks");
        assert_eq!(
            routine.parameters,
            [
                Parameter {
                    name: "issues".into(),
                    capability: "Issues".into()
                },
                Parameter {
                    name: "labels".into(),
                    capability: "Labels".into()
                },
            ]
        );
        assert_eq!(routine.effects, ["io.net"]);
        assert!(routine
            .source
            .contains("fn main(net: Net, issues: Issues, labels: Labels)"));
        assert!(routine.source.contains("plan(issues, labels)"));
        // The same plan is the same routine; any edit is another.
        assert_eq!(assemble(LABEL).unwrap().hash, routine.hash);
        let edited = LABEL.replace("\"bug\"", "\"question\"");
        assert_ne!(assemble(&edited).unwrap().hash, routine.hash);
    }

    #[test]
    fn what_a_plan_may_not_be_is_said() {
        let no_plan = assemble("fn other() -> Int { 1 }").unwrap_err();
        assert!(no_plan[0].contains("no function `plan`"), "{no_plan:?}");
        let with_net = assemble("fn plan(net: Net) -> Result { Ok(1) }").unwrap_err();
        assert!(
            with_net[0].contains("not a capability a plan may hold"),
            "{with_net:?}"
        );
        let main = assemble("fn plan() -> Result { Ok(1) }\nfn main() -> Int { 1 }").unwrap_err();
        assert!(main[0].contains("does not write `main`"), "{main:?}");
        // The checker's own diagnostics come back, each with its repair.
        let wrong = assemble(
            "fn plan(issues: Issues) -> Result uses { io.net } { issues.lst(\"a/b\", \"open\") }",
        )
        .unwrap_err();
        assert!(wrong.iter().any(|p| p.starts_with("W0208")), "{wrong:?}");
        // A definition the library has is not the plan's to redefine.
        let shadow = assemble("fn plan() -> Result { Ok(1) }\nfn headers() -> Map { Map.new() }")
            .unwrap_err();
        assert!(shadow.iter().any(|p| p.starts_with("W0200")), "{shadow:?}");
    }
}

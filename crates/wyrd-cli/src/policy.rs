//! The toolchain's side of policy (M29, ADR-0034): reading the operator's policy files,
//! `wyrd policy`, and the reports of what a policy refuses, with the grant that meets
//! the rule where a flag can.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{json, Value};
use wyrd_check::policy::{self, Fact, Facts, Note, Policies, Policy, Refusal, Unmet};
use wyrd_check::Checked;
use wyrd_syntax::ast::{Item, Module};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::Diagnostic;

/// How much of a policy's hash a report shows.
const SHORT: usize = 12;

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(SHORT)]
}

/// Read the operator's policy files: each file's path and text.
///
/// # Errors
///
/// A file that cannot be read.
pub(crate) fn read_files(files: &[String]) -> anyhow::Result<Vec<(String, String)>> {
    files
        .iter()
        .map(|file| {
            std::fs::read_to_string(file)
                .map(|text| (file.clone(), text))
                .map_err(|e| anyhow::anyhow!("reading the policy file {file}: {e}"))
        })
        .collect()
}

/// A policy, and the file it is in.
type Placed = (String, Policy);

/// A file that does not check, and what is wrong with it.
type Malformed = (String, Vec<Diagnostic>);

/// Every policy in the files, each with the file it is in; or what is wrong with one,
/// as a diagnostic in its file.
fn parse_all(files: &[(String, String)]) -> Result<Vec<Placed>, Malformed> {
    let mut all: Vec<Placed> = Vec::new();
    for (file, text) in files {
        let read = policy::read(text);
        if !read.diagnostics.is_empty() {
            return Err((file.clone(), read.diagnostics));
        }
        for policy in read.policies {
            if let Some((first, _)) = all.iter().find(|(_, p)| p.name.text == policy.name.text) {
                let message = format!(
                    "a second policy named `{}`, after the one in {first}: each needs its own name",
                    policy.name.text
                );
                let diagnostic =
                    Diagnostic::error(codes::POLICY_MALFORMED, message, policy.name.span);
                return Err((file.clone(), vec![diagnostic]));
            }
            all.push((file.clone(), policy));
        }
    }
    Ok(all)
}

/// The report of a policy file that does not check, in `schema`'s shape.
fn malformed_report(
    schema: &str,
    file: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    json: bool,
) -> String {
    if json {
        return json!({
            "schema": schema,
            "status": "rejected",
            "policy": file,
            "diagnostics": diagnostics,
        })
        .to_string();
    }
    let mut out = format!("the policy file {file} does not check:\n");
    for diagnostic in diagnostics {
        out.push_str(&diagnostic.render(text));
        out.push('\n');
    }
    out
}

/// The policies of `files`, held; `None` for no files; or the report, in `schema`'s
/// shape, of the first file that does not check.
pub(crate) fn load(
    files: &[(String, String)],
    schema: &str,
    json: bool,
) -> Result<Option<Arc<Policies>>, String> {
    if files.is_empty() {
        return Ok(None);
    }
    match parse_all(files) {
        Ok(all) => {
            let held = Policies::new(all.into_iter().map(|(_, policy)| policy).collect())?;
            Ok(Some(Arc::new(held)))
        }
        Err((file, diagnostics)) => {
            let text = files
                .iter()
                .find(|(path, _)| *path == file)
                .map_or("", |(_, text)| text.as_str());
            Err(malformed_report(schema, &file, text, &diagnostics, json))
        }
    }
}

/// Where a rule is held, as `wyrd policy` says it.
fn held_where(rule: &policy::Rule) -> &'static str {
    match (&rule.what, &rule.when) {
        (policy::What::DenyEffect(_), None) => {
            "by `wyrd check`, before a run, and at every effect it performs"
        }
        (policy::What::DenyEffect(_), Some(_)) => {
            "before a run, and at every effect it performs, for the principal acting"
        }
        (policy::What::Require(_), _) => "before a run, for the run's principal",
        (policy::What::DenyAdmit, _) => "by `wyrd admit`",
        (policy::What::DenyFlow(_), None) => {
            "at every sink it covers, before the clearances, for data carrying a label it denies"
        }
        (policy::What::DenyFlow(_), Some(_)) => {
            "at every sink it covers, before the clearances, for data carrying a label it \
             denies, for the principal acting"
        }
    }
}

fn rule_kind(rule: &policy::Rule) -> &'static str {
    match rule.what {
        policy::What::DenyEffect(_) => "deny-effect",
        policy::What::Require(_) => "require",
        policy::What::DenyAdmit => "deny-admit",
        policy::What::DenyFlow(_) => "deny-flow",
    }
}

/// A rule as `wyrd policy --json` lists it: its kind, its canonical text, where it is
/// held, and for a flow rule its parts as data (M34).
fn rule_json(rule: &policy::Rule) -> Value {
    let mut value = json!({
        "kind": rule_kind(rule),
        "rule": policy::rule_text(rule),
        "held": held_where(rule),
    });
    if let policy::What::DenyFlow(flow) = &rule.what {
        value["flow"] = crate::flows::parts(flow);
    }
    value
}

/// `wyrd policy`: each policy in the files, in canonical form, with its hash and where
/// each rule is held (`wyrd.policy.v0`).
pub(crate) fn policy_report(files: &[(String, String)], json: bool) -> (String, bool) {
    let all = match parse_all(files) {
        Ok(all) => all,
        Err((file, diagnostics)) => {
            let text = files
                .iter()
                .find(|(path, _)| *path == file)
                .map_or("", |(_, text)| text.as_str());
            return (
                malformed_report("wyrd.policy.v0", &file, text, &diagnostics, json),
                true,
            );
        }
    };
    if json {
        let policies: Vec<Value> = all
            .iter()
            .map(|(file, policy)| {
                let rules: Vec<Value> = policy.rules.iter().map(rule_json).collect();
                json!({
                    "name": policy.name.text,
                    "hash": policy::hash(policy),
                    "file": file,
                    "text": policy::canonical(policy),
                    "rules": rules,
                })
            })
            .collect();
        let value = json!({
            "schema": "wyrd.policy.v0",
            "files": files.iter().map(|(path, _)| path).collect::<Vec<_>>(),
            "policies": policies,
        });
        return (value.to_string(), false);
    }
    let mut out = String::new();
    let mut rules = 0;
    for (file, policy) in &all {
        let _ = writeln!(
            out,
            "policy {}  {}  ({file})",
            policy.name.text,
            short(&policy::hash(policy))
        );
        for rule in &policy.rules {
            rules += 1;
            let _ = writeln!(out, "    {}", policy::rule_text(rule));
            let _ = writeln!(out, "      held {}", held_where(rule));
        }
    }
    let _ = write!(
        out,
        "{} policies, {} rules: each policy is its hash, taken over `{}` and its canonical text",
        all.len(),
        rules,
        policy::SCHEMA
    );
    (out, false)
}

/// The grants as written that a flag edit removes and adds to meet `unmet`: none when
/// no flag can.
struct GrantEdit {
    remove: Vec<String>,
    add: Vec<String>,
}

impl GrantEdit {
    fn describe(&self) -> String {
        let flags = |flags: &[String]| {
            flags
                .iter()
                .map(|flag| format!("`--grant {flag}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match (self.remove.is_empty(), self.add.is_empty()) {
            (true, _) => format!("run with {}", flags(&self.add)),
            (false, true) => format!("run without {}", flags(&self.remove)),
            (false, false) => format!(
                "run with {} in place of {}",
                flags(&self.add),
                flags(&self.remove)
            ),
        }
    }
}

/// The edit to the grants as written that meets `unmet`.
fn grant_edit(unmet: &Unmet, written: &[String]) -> Option<GrantEdit> {
    let key_of = |flag: &str| {
        flag.split_once('=')
            .map(|(key, value)| (key.to_string(), value.to_string()))
    };
    match unmet {
        Unmet::AtMost { fact, value } => {
            let shown = if fact == "model.usd" {
                policy::number_text(*value)
            } else {
                (value / 1_000_000_000).to_string()
            };
            let remove: Vec<String> = written
                .iter()
                .filter(|flag| key_of(flag).is_some_and(|(key, _)| key == *fact))
                .cloned()
                .collect();
            Some(GrantEdit {
                remove,
                add: vec![format!("{fact}={shown}")],
            })
        }
        Unmet::Within { fact, allowed } => {
            let shape = policy::fact(fact)?.shape;
            let inside = |member: &str| {
                allowed
                    .iter()
                    .any(|listed| policy::covers(shape, listed, member))
            };
            let mut edit = GrantEdit {
                remove: Vec::new(),
                add: Vec::new(),
            };
            for flag in written {
                let Some((key, value)) = key_of(flag) else {
                    continue;
                };
                match (fact.as_str(), key.as_str()) {
                    ("net.hosts", "net") if value == "*" || !inside(&value) => {
                        edit.remove.push(flag.clone());
                    }
                    ("net.methods", "net.methods") => edit.remove.push(flag.clone()),
                    ("model.ids", "model") if !inside(&value) => edit.remove.push(flag.clone()),
                    ("fs.read", "fs.read")
                    | ("fs.write", "fs.write")
                    | ("declassify.labels", "declassify")
                        if !inside(&value) =>
                    {
                        edit.remove.push(flag.clone());
                    }
                    ("fs.read", "fs") if !inside(&value) => {
                        edit.remove.push(flag.clone());
                        edit.add.push(format!("fs.write={value}"));
                    }
                    ("fs.write", "fs") if !inside(&value) => {
                        edit.remove.push(flag.clone());
                        edit.add.push(format!("fs.read={value}"));
                    }
                    _ => {}
                }
            }
            if fact == "net.methods" {
                let methods: Vec<String> = allowed.iter().map(|m| m.to_ascii_uppercase()).collect();
                edit.add.push(format!("net.methods={}", methods.join(",")));
            }
            // `net=*` narrowed to what the rule allows, rather than to nothing.
            if fact == "net.hosts" && edit.remove.iter().any(|flag| flag == "net=*") {
                for host in allowed.iter().filter(|host| *host != "*") {
                    let flag = format!("net={host}");
                    if !written.contains(&flag) {
                        edit.add.push(flag);
                    }
                }
            }
            (!edit.remove.is_empty() || !edit.add.is_empty()).then_some(edit)
        }
    }
}

/// The refusal as a diagnostic, and its repair when a flag edit meets the rule.
pub(crate) fn refusal_json(refusal: &Refusal, written: &[String]) -> Value {
    let edit = refusal
        .unmet
        .as_ref()
        .and_then(|unmet| grant_edit(unmet, written));
    let repair = edit.map(|edit| {
        json!({
            "description": edit.describe(),
            "remove": edit.remove,
            "add": edit.add,
        })
    });
    json!({
        "code": codes::POLICY_REFUSES_RUN,
        "policy": refusal.policy,
        "hash": refusal.hash,
        "rule": refusal.rule,
        "why": refusal.why,
        "repair": repair,
    })
}

/// The report of a run a policy refuses before it starts (`W7003`).
pub(crate) fn refusal_report(
    facts: serde_json::Map<String, Value>,
    refused: &[Refusal],
    written: &[String],
    json: bool,
) -> String {
    if json {
        let mut facts = facts;
        let refusals: Vec<Value> = refused.iter().map(|r| refusal_json(r, written)).collect();
        facts.insert("refusals".into(), refusals.into());
        return Value::Object(facts).to_string();
    }
    let mut out = String::from("not run — a policy the run is held to refuses it:\n");
    for refusal in refused {
        let _ = writeln!(
            out,
            "error[{}]: policy `{}` ({}) refuses the run: {}\n  rule: {}",
            codes::POLICY_REFUSES_RUN,
            refusal.policy,
            short(&refusal.hash),
            refusal.why,
            refusal.rule
        );
        match refusal
            .unmet
            .as_ref()
            .and_then(|unmet| grant_edit(unmet, written))
        {
            Some(edit) => {
                let _ = writeln!(out, "  repair: {}", edit.describe());
            }
            None => {
                let _ = writeln!(
                    out,
                    "  no flag meets it: the remedy is a change to the code or to the policy"
                );
            }
        }
    }
    out
}

/// What `wyrd check --policy` adds: each function whose row holds an effect a policy
/// denies outright (`W7002`). A rule with a `when` depends on the run, and waits for it.
pub(crate) fn denied_diagnostics(
    module: &Module,
    checked: &Checked,
    policies: &Policies,
) -> Vec<Diagnostic> {
    let outright = policies.denied_outright();
    let mut found = Vec::new();
    for function in &checked.functions {
        let span = module.items.iter().find_map(|item| match item {
            Item::Fn { sig, .. } if sig.name.text == function.name => Some(sig.name.span),
            _ => None,
        });
        let Some(span) = span else { continue };
        for (effect, refusal) in &outright {
            if function.row.contains(effect) {
                found.push(Diagnostic::error(
                    codes::POLICY_DENIES_EFFECT,
                    format!(
                        "`{}` performs `{effect}`, which policy `{}` ({}) denies outright \
                         (`{}`); the remedy is a change to the code or to the policy",
                        function.name,
                        refusal.policy,
                        short(&refusal.hash),
                        refusal.rule
                    ),
                    span,
                ));
            }
        }
    }
    found
}

/// The facts of an admission (M27, M25): its property tests, its holes, and its author.
pub(crate) fn admission_facts(
    summary: &wyrd_check::obligations::Summary,
    author: &wyrd_eval::Principal,
) -> Facts {
    let count = |n: usize| Fact::Count(u64::try_from(n).unwrap_or(u64::MAX));
    let mut facts = Facts::new();
    facts.insert("contracts.failed", count(summary.property_failed));
    facts.insert("contracts.held", count(summary.property_held));
    facts.insert("contracts.untested", count(summary.property_not_run));
    facts.insert("holes", count(summary.holes));
    facts.insert(
        "author.kind",
        Fact::Text(wyrd_eval::policy::kind_of(author)),
    );
    facts.insert(
        "author.chain",
        Fact::Set(Some(wyrd_eval::policy::chain_of(author))),
    );
    facts
}

/// The policies a run was held to, as a report's line says them: `ModelSpend@3f2a…`.
pub(crate) fn notes_line(notes: &[Note]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let named: Vec<String> = notes
        .iter()
        .map(|note| format!("{}@{}", note.name, short(&note.hash)))
        .collect();
    Some(format!("policies: {}", named.join(", ")))
}

/// The policies as a JSON report lists them: name and hash.
pub(crate) fn notes_json(notes: &[Note]) -> Value {
    notes
        .iter()
        .map(|note| json!({"name": note.name, "hash": note.hash}))
        .collect::<Vec<_>>()
        .into()
}

/// The names of the effects in `row`, for the pre-flight: the entry point's row.
pub(crate) fn row_of(checked: &Checked, entry: &str) -> BTreeSet<String> {
    checked
        .effects_of(entry)
        .map(|row| row.to_vec().into_iter().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(flags: &[&str]) -> Vec<String> {
        flags.iter().map(|f| (*f).to_string()).collect()
    }

    #[test]
    fn a_budget_is_set_and_a_host_dropped_to_meet_a_rule() {
        let edit = grant_edit(
            &Unmet::AtMost {
                fact: "model.usd".into(),
                value: 5_000_000_000,
            },
            &written(&["model=anthropic/x", "model.usd=20"]),
        )
        .unwrap();
        assert_eq!(edit.remove, ["model.usd=20"]);
        assert_eq!(edit.add, ["model.usd=5"]);
        assert_eq!(
            edit.describe(),
            "run with `--grant model.usd=5` in place of `--grant model.usd=20`"
        );
        let edit = grant_edit(
            &Unmet::Within {
                fact: "net.hosts".into(),
                allowed: vec!["api.github.com".into()],
            },
            &written(&["net=api.github.com:443", "net=example.com", "fs.read=data"]),
        )
        .unwrap();
        assert_eq!(edit.remove, ["net=example.com"]);
        assert!(edit.add.is_empty());
        // `fs=` grants both; meeting `fs.write within [...]` keeps the reading.
        let edit = grant_edit(
            &Unmet::Within {
                fact: "fs.write".into(),
                allowed: vec!["out".into()],
            },
            &written(&["fs=data", "fs.write=out/reports"]),
        )
        .unwrap();
        assert_eq!(edit.remove, ["fs=data"]);
        assert_eq!(edit.add, ["fs.read=data"]);
    }
}

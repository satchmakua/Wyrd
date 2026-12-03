//! `wyrd audit <file>` (M30, ADR-0035, §16.1): for one entry point, what it can ever do
//! and what it takes, everything it reaches and who wrote it, what the checker held it
//! to, and whether a run of it would start under the grants and policies given. It runs
//! nothing and reaches nothing: it reads the source, the store, and the policy files.
//!
//! Where the module declares labels, or a `--label` or `--clear` names one, it also
//! says what is declared of them and where they can go (M33, ADR-0042): see
//! [`crate::reach`]. For each flow rule of the policies given, it says what the rule
//! covers, where it denies, and what the checker sees arrive there (M34, ADR-0043): see
//! [`crate::flows`].

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::{json, Value};
use wyrd_check::obligations::Report;
use wyrd_check::policy::{Bearing, Policies, Refusal};
use wyrd_check::{check_module, Checked, EffectRow, EffectSource};
use wyrd_eval::{Grants, Principal, Ungranted};
use wyrd_store::authorship::Log;
use wyrd_syntax::ast::{Item, Module, Path, Type};
use wyrd_syntax::{definition_hash, parse, Diagnostic};

use crate::journal::{plural, utc};

/// The schema of `wyrd audit --json`.
const SCHEMA: &str = "wyrd.audit.v0";

/// What the design has an audit enumerate, which the language does not have yet.
const NOT_YET: &[&str] = &["`unsafe` blocks (§9.10)", "foreign declarations (§12.2)"];

/// What an audit is of.
pub(crate) struct Audit<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub entry: &'a str,
    /// The grants and the principal a run would be given, when any were named.
    pub run: Option<(&'a Grants, &'a Principal)>,
    pub policies: Option<&'a Policies>,
    /// The store's log, if there is one.
    pub store: Option<&'a str>,
    /// The labels and clearances a run would be given, when any were named (M33).
    pub rules: Option<&'a wyrd_eval::labels::Rules>,
}

/// One capability the entry point takes, and the grant that supplies it.
struct Taken {
    parameter: String,
    capability: String,
    flag: String,
}

/// The capability a module declares: its operations, and what an operator can narrow
/// it by.
struct Declared {
    name: String,
    operations: Vec<(String, Vec<String>)>,
    narrowed_by: BTreeSet<String>,
}

/// A run judged under the grants and policies given.
struct Judged<'a> {
    grants: &'a Grants,
    principal: &'a Principal,
    ungranted: Vec<Ungranted>,
    refused: Vec<Refusal>,
}

impl Judged<'_> {
    fn would_start(&self) -> bool {
        self.ungranted.is_empty() && self.refused.is_empty()
    }
}

/// Everything an audit found, before it is written down.
struct Findings<'a> {
    row: BTreeSet<String>,
    row_source: &'static str,
    takes: Vec<Taken>,
    suggested: Vec<String>,
    principals: Vec<String>,
    declares: Vec<Declared>,
    /// Each definition the entry point reaches, with its hash.
    reach: Vec<(&'a Item, String)>,
    report: Report,
    run: Option<Judged<'a>>,
    bearing: Vec<Bearing>,
    /// What each flow rule among them covers, denies, and excepts (M34).
    flows: Vec<crate::flows::FlowAudit>,
    /// What is declared of labels and where they can go, where anything is.
    labels: Option<crate::reach::LabelAudit>,
}

fn declared(module: &Module) -> Vec<Declared> {
    module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Capability {
                name, operations, ..
            } => {
                let mut narrowed_by = BTreeSet::new();
                let operations = operations
                    .iter()
                    .map(|sig| {
                        for param in &sig.params {
                            if param.name.text != "self" {
                                narrowed_by.insert(param.name.text.clone());
                            }
                        }
                        let row = sig.uses.iter().map(Path::dotted).collect();
                        (sig.name.text.clone(), row)
                    })
                    .collect();
                Some(Declared {
                    name: name.text.clone(),
                    operations,
                    narrowed_by,
                })
            }
            _ => None,
        })
        .collect()
}

/// The least filesystem grant the row needs: `fs.read` for a row that only reads, and
/// `fs.write` for one that only writes, where `fs` would grant both.
fn least_flag(grant: &str, row: &BTreeSet<String>) -> Option<String> {
    if grant != "fs" {
        return None;
    }
    match (row.contains("io.fs.read"), row.contains("io.fs.write")) {
        (true, false) => Some("--grant fs.read=<path>".to_string()),
        (false, true) => Some("--grant fs.write=<path>".to_string()),
        _ => None,
    }
}

/// A row as a program writes it: `uses { a, b }`, or `uses {}`.
fn uses(row: &[String]) -> String {
    if row.is_empty() {
        "uses {}".to_string()
    } else {
        format!("uses {{ {} }}", row.join(", "))
    }
}

/// The entry point's parameters that are principals.
fn principals(module: &Module, entry: &str) -> Vec<String> {
    module
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fn { sig, .. } if sig.name.text == entry => Some(
                sig.params
                    .iter()
                    .filter(|param| {
                        matches!(&param.ty, Some(Type::Named { path, .. }) if path.dotted() == "Principal")
                    })
                    .map(|param| param.name.text.clone())
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

/// The audit of a module that does not check, or of an entry point it does not define.
fn not_audited(
    audit: &Audit,
    status: &str,
    why: &str,
    diagnostics: &[Diagnostic],
    json: bool,
) -> String {
    if json {
        return json!({
            "schema": SCHEMA,
            "file": audit.path,
            "entry": audit.entry,
            "status": status,
            "error": why,
            "diagnostics": diagnostics,
        })
        .to_string();
    }
    let mut out = String::new();
    for diagnostic in diagnostics {
        out.push_str(&diagnostic.render(audit.source));
        out.push('\n');
    }
    let _ = writeln!(out, "{}: not audited — {why}", audit.path);
    out
}

/// `wyrd audit`: the report, and whether it failed (a module that does not check, an
/// entry point that is not there, or a run the grants and policies given would refuse).
pub(crate) fn audit_report(audit: &Audit, json: bool) -> (String, bool) {
    let parsed = parse(audit.source);
    let mut diagnostics = parsed.diagnostics.clone();
    let checked = parsed.is_whole().then(|| check_module(&parsed.module));
    if let Some(checked) = &checked {
        diagnostics.extend(checked.diagnostics.iter().cloned());
    }
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    let Some(checked) = checked.filter(|_| diagnostics.is_empty()) else {
        let why = "the checker rejects it; `wyrd check` gives the repair of each diagnostic";
        return (
            not_audited(audit, "rejected", why, &diagnostics, json),
            true,
        );
    };
    let log = match audit.store.map(Log::read) {
        None => Log::empty(),
        Some(Ok(log)) => log,
        Some(Err(broken)) => {
            let why = format!("the store is {broken}");
            return (not_audited(audit, "broken-store", &why, &[], json), true);
        }
    };
    let Some(found) = Findings::of(audit, &parsed.module, &checked) else {
        let why = format!("`{}` is not a function {} defines", audit.entry, audit.path);
        return (not_audited(audit, "no-entry", &why, &[], json), true);
    };
    let refused = found.run.as_ref().is_some_and(|run| !run.would_start());
    let out = if json {
        found.json(audit, &checked, &log).to_string()
    } else {
        found.text(audit, &checked, &log)
    };
    (out, refused)
}

impl<'a> Findings<'a> {
    /// What an audit finds of the entry point, or `None` if the module does not define it.
    fn of(audit: &Audit<'a>, module: &'a Module, checked: &Checked) -> Option<Findings<'a>> {
        let entry = checked.functions.iter().find(|f| f.name == audit.entry)?;
        let row: BTreeSet<String> = entry.row.to_vec().into_iter().collect();
        let row_source = match entry.source {
            EffectSource::Declared => "declared",
            EffectSource::Inferred => "inferred",
        };
        // Every capability the entry point takes: with nothing granted, each is one a
        // run would be refused for, which names the grant that supplies it.
        let takes = wyrd_eval::ungranted(module, audit.entry, &Grants::default())
            .into_iter()
            .map(|m| Taken {
                parameter: m.parameter.clone(),
                capability: m.capability.to_string(),
                flag: least_flag(m.grant, &row).unwrap_or_else(|| m.flag()),
            })
            .collect();
        let reached = crate::store::reachable(module, audit.entry);
        // What the checker held what it reaches to.
        let mut report = wyrd_check::obligations::report(module, checked);
        crate::property::attach(&mut report, module);
        let reached_names: BTreeSet<&str> = reached.iter().filter_map(|item| item.name()).collect();
        report
            .definitions
            .retain(|definition| reached_names.contains(definition.name.as_str()));
        // Under the grants given: what a run would still lack, and what would refuse it.
        let run = audit.run.map(|(grants, principal)| Judged {
            grants,
            principal,
            ungranted: wyrd_eval::ungranted(module, audit.entry, grants),
            refused: audit.policies.map_or_else(Vec::new, |policies| {
                policies.refuse_run(&wyrd_eval::policy::run_facts(grants, principal), &row)
            }),
        });
        let facts = audit
            .run
            .map(|(grants, principal)| wyrd_eval::policy::run_facts(grants, principal));
        let bearing = audit
            .policies
            .map_or_else(Vec::new, |policies| policies.bearing(&row, facts.as_ref()));
        let granted = audit.run.map(|(grants, _)| grants);
        let flows = audit.policies.map_or_else(Vec::new, |policies| {
            crate::flows::FlowAudit::of(
                module,
                &reached,
                &row,
                granted,
                audit.rules,
                policies,
                facts.as_ref(),
            )
        });
        let labels =
            crate::reach::LabelAudit::of(module, &reached, &row, granted, audit.rules, &flows);
        Some(Findings {
            row,
            row_source,
            takes,
            suggested: crate::suggested_grants(module),
            principals: principals(module, audit.entry),
            declares: declared(module),
            reach: reached
                .into_iter()
                .map(|item| (item, definition_hash(item).to_hex()))
                .collect(),
            report,
            run,
            bearing,
            flows,
            labels,
        })
    }

    /// Each rule the run is held to, as `policies` of the report lists them: how it
    /// bears on the entry point, and for a flow rule, what it covers (M34). An entry
    /// for any other rule is what it was.
    fn policies_json(&self, source: &str) -> Vec<Value> {
        self.bearing
            .iter()
            .enumerate()
            .map(|(position, bearing)| {
                let mut entry = json!(bearing);
                if let Some(flow) = self.flows.iter().find(|flow| flow.position == position) {
                    entry["flow"] = flow.json(source);
                }
                entry
            })
            .collect()
    }

    fn json(&self, audit: &Audit, checked: &Checked, log: &Log) -> Value {
        let reach: Vec<Value> = self
            .reach
            .iter()
            .map(|(item, hash)| {
                let admission = log.latest(hash);
                json!({
                    "kind": item.kind(),
                    "name": item.name(),
                    "hash": hash,
                    "row": item.name().and_then(|name| checked.effects_of(name)).map(EffectRow::to_vec),
                    "recorded": admission.is_some(),
                    "admission": admission,
                })
            })
            .collect();
        let run = self.run.as_ref().map(|run| {
            json!({
                "grants": run.grants.written,
                "principal": run.principal.to_string(),
                "ungranted": run.ungranted.iter().map(|m| json!({
                    "parameter": m.parameter,
                    "capability": m.capability,
                    "flag": m.flag(),
                })).collect::<Vec<_>>(),
                "refusals": run.refused.iter().map(|r| crate::policy::refusal_json(r, &run.grants.written)).collect::<Vec<_>>(),
                "would_start": run.would_start(),
            })
        });
        let refused = self.run.as_ref().is_some_and(|run| !run.would_start());
        let mut value = json!({
            "schema": SCHEMA,
            "file": audit.path,
            "entry": audit.entry,
            "status": if refused { "refused" } else { "audited" },
            "ceiling": {
                "row": self.row,
                "row_source": self.row_source,
                "takes": self.takes.iter().map(|t| json!({
                    "parameter": t.parameter,
                    "capability": t.capability,
                    "flag": t.flag,
                })).collect::<Vec<_>>(),
                "principal": self.principals,
                "named_grants": self.suggested,
                "declares": self.declares.iter().map(|d| json!({
                    "name": d.name,
                    "operations": d.operations.iter().map(|(name, row)| json!({"name": name, "row": row})).collect::<Vec<_>>(),
                    "narrowed_by": d.narrowed_by,
                })).collect::<Vec<_>>(),
            },
            "reach": reach,
            "obligations": crate::verify::report_json(audit.path, audit.source, &self.report),
            "run": run,
            "policies": self.policies_json(audit.source),
            "not_yet": NOT_YET,
            "store": { "head": log.head(), "entries": log.len() },
        });
        // There only where the module or a flag says something of labels, so the audit
        // of any other module is what it was.
        if let Some(labels) = &self.labels {
            value["labels"] = labels.json(audit.source);
        }
        value
    }

    fn text(&self, audit: &Audit, checked: &Checked, log: &Log) -> String {
        let mut out = format!(
            "{}: an audit of `{}`, before anything runs (§16.1)\n",
            audit.path, audit.entry
        );
        self.ceiling_text(&mut out);
        self.reach_text(&mut out, audit, checked, log);
        self.held_text(&mut out, audit);
        self.run_text(&mut out);
        self.policies_text(&mut out, audit.source);
        if let Some(labels) = &self.labels {
            labels.text(&mut out, audit.source);
        }
        let _ = writeln!(
            out,
            "\nnot in the language yet: {}; none to enumerate",
            NOT_YET.join(", ")
        );
        out
    }

    fn ceiling_text(&self, out: &mut String) {
        let row: Vec<String> = self.row.iter().cloned().collect();
        let _ = writeln!(out, "\nthe ceiling");
        let _ = writeln!(
            out,
            "  performs   at most `{}` ({}): a run stops at any other effect",
            uses(&row),
            self.row_source
        );
        if self.takes.is_empty() && self.principals.is_empty() {
            let _ = writeln!(out, "  takes      no authority: it runs on nothing granted");
        }
        for (i, taken) in self.takes.iter().enumerate() {
            let label = if i == 0 { "takes" } else { "" };
            let _ = writeln!(
                out,
                "  {label:<10} {}: {}, supplied by `{}`",
                taken.parameter, taken.capability, taken.flag
            );
        }
        for principal in &self.principals {
            let label = if self.takes.is_empty() { "takes" } else { "" };
            let _ = writeln!(
                out,
                "  {label:<10} {principal}: Principal, the principal the run acts as (`--as`)"
            );
        }
        if !self.suggested.is_empty() {
            let named: Vec<String> = self.suggested.iter().map(|g| format!("`{g}`")).collect();
            let _ = writeln!(
                out,
                "  names      {} (in the program's own text)",
                named.join(", ")
            );
        }
        if self.declares.is_empty() {
            let _ = writeln!(out, "  declares   no capability of its own");
        }
        for capability in &self.declares {
            let operations: Vec<String> = capability
                .operations
                .iter()
                .map(|(name, row)| format!("{name} ({})", row.join(", ")))
                .collect();
            let narrowed: Vec<String> = capability
                .narrowed_by
                .iter()
                .map(|param| format!("`{}.{param}=…`", capability.name))
                .collect();
            let _ = writeln!(
                out,
                "  declares   {}: {}; narrowed by {}",
                capability.name,
                operations.join(", "),
                if narrowed.is_empty() {
                    "nothing".to_string()
                } else {
                    narrowed.join(", ")
                }
            );
        }
    }

    fn reach_text(&self, out: &mut String, audit: &Audit, checked: &Checked, log: &Log) {
        let _ = writeln!(
            out,
            "\nwhat it reaches: {}",
            plural(self.reach.len(), "definition")
        );
        for (item, hash) in &self.reach {
            let shown = item
                .name()
                .and_then(|name| checked.effects_of(name))
                .map_or_else(String::new, |row| uses(&row.to_vec()));
            let who = match log.latest(hash) {
                None if audit.store.is_some() => "not on the record".to_string(),
                None => String::new(),
                Some(admission) => {
                    format!("{} · {}", admission.author.chain, utc(admission.at_ms))
                }
            };
            let line = format!(
                "  {:<10} {:<22} {}  {:<28} {who}",
                item.kind(),
                item.name().unwrap_or_default(),
                &hash[..16],
                shown
            );
            let _ = writeln!(out, "{}", line.trim_end());
        }
        if audit.store.is_none() {
            let _ = writeln!(
                out,
                "  (no store found: who wrote each is what `wyrd admit` recorded, in `--store <dir>`)"
            );
        }
    }

    fn held_text(&self, out: &mut String, audit: &Audit) {
        let _ = writeln!(out, "\nwhat the checker held it to");
        for definition in &self.report.definitions {
            if matches!(definition.kind, "fn" | "hole")
                && definition
                    .classes
                    .iter()
                    .any(|graded| !graded.held.is_empty())
            {
                crate::verify::function_text(out, audit.source, definition);
            }
        }
        let mut summary = String::new();
        crate::verify::summary_text(&mut summary, &self.report.summary());
        for line in summary.lines() {
            let _ = writeln!(out, "  {line}");
        }
    }

    fn run_text(&self, out: &mut String) {
        let _ = writeln!(out, "\nunder the grants given");
        let Some(run) = &self.run else {
            let needs = if self.takes.is_empty() {
                ", and it takes nothing, so a run of it would start".to_string()
            } else {
                let flags: Vec<String> =
                    self.takes.iter().map(|t| format!("`{}`", t.flag)).collect();
                format!(
                    ", so a run is refused until it is granted {}",
                    flags.join(", ")
                )
            };
            let _ = writeln!(out, "  none given: nothing is granted by default{needs}");
            return;
        };
        let granted = if run.grants.written.is_empty() {
            "nothing".to_string()
        } else {
            run.grants.written.join(", ")
        };
        let _ = writeln!(out, "  granted    {granted} · as {}", run.principal);
        for missing in &run.ungranted {
            let _ = writeln!(
                out,
                "  ungranted  {}: {} — `{}`",
                missing.parameter,
                missing.capability,
                missing.flag()
            );
        }
        if !run.refused.is_empty() {
            let report = crate::policy::refusal_report(
                serde_json::Map::new(),
                &run.refused,
                &run.grants.written,
                false,
            );
            for line in report.lines().skip(1) {
                let _ = writeln!(out, "  {line}");
            }
        }
        let verdict = if run.would_start() {
            "a run of it would start"
        } else {
            "a run of it would be refused before it starts"
        };
        let _ = writeln!(out, "  → {verdict}");
    }

    fn policies_text(&self, out: &mut String, source: &str) {
        if self.bearing.is_empty() {
            return;
        }
        let _ = writeln!(out, "\npolicies");
        let mut last = "";
        for (position, rule) in self.bearing.iter().enumerate() {
            if rule.policy != last {
                let _ = writeln!(out, "  {} ({})", rule.policy, &rule.hash[..12]);
                last = &rule.policy;
            }
            let _ = writeln!(out, "    {}\n      {}", rule.rule, rule.bears.describe());
            if let Some(flow) = self.flows.iter().find(|flow| flow.position == position) {
                flow.text(out, source);
            }
        }
    }
}

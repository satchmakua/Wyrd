//! `wyrd admit` and `wyrd authors`: authorship provenance (§6.5).
//!
//! `admit` is how a definition enters a codebase on the record. A patch — a file of
//! definitions, each replacing the one of its name or added if new — is applied to the
//! module, and the result checked. Rejected, nothing changes, and the diagnostics say
//! why. Accepted, the store records for each definition that changed: its content hash,
//! its author as a principal chain, the instruction it was written against, and what
//! was checked and what was not; and then the module is written. Without a patch,
//! `admit` adopts the module as it stands: every definition not yet on the record is
//! recorded as its author's.
//!
//! `authors` answers the questions §6.5 says the record exists for: which definitions
//! reachable from an entry point were authored by whom — `--by model:claude-x` for every
//! version of a model, a whole chain's link for a person or an agent.
//!
//! Both are pure functions of the texts they are given; the command does the I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{json, Value};
use wyrd_check::obligations::Report;
use wyrd_store::authorship::{Admission, Appending, Log, Verification, MAGIC};
use wyrd_store::{Principal, PrincipalRecord};
use wyrd_syntax::ast::{Expr, FnBody, FnSig, Item, Module, Pattern, Type};
use wyrd_syntax::{definition_hash, format_item, parse, Diagnostic};

use crate::journal::{plural, utc};

/// What admission checks, and what it does not yet (§11.1). Types are checked where
/// the change states them and no further: what it leaves unstated is checked only as it
/// runs, so that is named as not checked here.
fn verification() -> Verification {
    Verification {
        checked: [
            "names",
            "effects",
            "capabilities",
            "handlers",
            "grant contexts",
            "stated types",
            "exhaustiveness",
        ]
        .map(String::from)
        .to_vec(),
        not_checked: ["unstated types", "contracts"].map(String::from).to_vec(),
    }
}

/// What `wyrd admit` decided, and what the command has to write.
#[derive(Debug)]
pub struct Admitted {
    /// The report to print.
    pub report: String,
    /// Whether the admission was refused.
    pub failed: bool,
    /// The module's new text, when a patch changed it.
    pub module: Option<String>,
    /// What to add to the store's log: whole, with its first line, if the log is new.
    pub store: Option<String>,
}

impl Admitted {
    fn refused(report: String) -> Self {
        Admitted {
            report,
            failed: true,
            module: None,
            store: None,
        }
    }
}

/// The inputs of one admission.
#[derive(Debug)]
pub struct Admit<'a> {
    /// The module's path, as the operator named it.
    pub module_path: &'a str,
    /// The module's text as it stands.
    pub module: &'a str,
    /// The patch's path and text, if one is being admitted.
    pub patch: Option<(&'a str, &'a str)>,
    /// Who wrote the code being admitted.
    pub author: &'a Principal,
    /// The instruction's path and text, if the code was written against one.
    pub instruction: Option<(&'a str, &'a str)>,
    /// The store's log as it stands, if there is one yet.
    pub store: Option<&'a str>,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The policies the admission is held to (M29): a `deny admit` that holds refuses
    /// it, and nothing is written.
    pub policies: Option<&'a wyrd_check::policy::Policies>,
}

/// One definition's part in an admission.
struct Change<'m> {
    item: &'m Item,
    hash: String,
    replaces: Option<String>,
    /// `new`, `replaced`, `adopted`, or — for one already on the record — `unchanged`.
    how: &'static str,
}

/// Each definition of `module` by name, with its content hash.
fn hashes(module: &Module) -> BTreeMap<String, String> {
    module
        .items
        .iter()
        .filter(|item| item.is_definition())
        .filter_map(|item| Some((item.name()?.to_string(), definition_hash(item).to_hex())))
        .collect()
}

fn render(diagnostics: &[Diagnostic], source: &str) -> String {
    let mut out = String::new();
    for diagnostic in diagnostics {
        out.push_str(&diagnostic.render(source));
        out.push('\n');
    }
    out
}

/// A patch may leave off the `module` line: it is a file of definitions.
fn patch_source(text: &str) -> String {
    let starts_with_module = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("//"))
        .is_some_and(|line| line.starts_with("module "));
    if starts_with_module {
        text.to_string()
    } else {
        format!("module patch\n{text}")
    }
}

/// The module with the patch applied: each of the patch's definitions in place of the
/// module's of the same name, or added at the end.
fn apply_patch(module_text: &str, module: &Module, patch_text: &str, patch: &Module) -> String {
    let mut replacements: Vec<(usize, usize, &str)> = Vec::new();
    let mut additions = String::new();
    for item in patch.items.iter().filter(|item| item.is_definition()) {
        let span = item.span();
        let text = &patch_text[span.start as usize..span.end as usize];
        let existing = module
            .items
            .iter()
            .find(|old| old.is_definition() && old.name() == item.name());
        if let Some(old) = existing {
            let old = old.span();
            replacements.push((old.start as usize, old.end as usize, text));
        } else {
            additions.push_str("\n\n");
            additions.push_str(text);
        }
    }
    replacements.sort_by_key(|&(start, _, _)| std::cmp::Reverse(start));
    let mut out = module_text.to_string();
    for (start, end, text) in replacements {
        out.replace_range(start..end, text);
    }
    if !additions.is_empty() {
        let trimmed = out.trim_end().len();
        out.truncate(trimmed);
        out.push_str(&additions);
        out.push('\n');
    }
    out
}

/// `wyrd admit`: check a patch against its module (or adopt the module as it is) and,
/// if it passes, say what to record and what to write.
#[must_use]
pub fn admit_report(admit: &Admit, json: bool) -> Admitted {
    let log = match admit.store.map(Log::read) {
        None => Log::empty(),
        Some(Ok(log)) => log,
        Some(Err(broken)) => {
            return Admitted::refused(refusal(
                admit,
                json,
                &format!("the store is {broken}: nothing can be admitted to it"),
                &[],
                "",
            ))
        }
    };
    let before = parse(admit.module);
    if before.has_errors() {
        return Admitted::refused(refusal(
            admit,
            json,
            "the module does not parse",
            &before.diagnostics,
            admit.module,
        ));
    }
    let candidate = match admit.patch {
        None => admit.module.to_string(),
        Some((_, patch_text)) => {
            let patch_text = patch_source(patch_text);
            let patch = parse(&patch_text);
            if patch.has_errors() {
                return Admitted::refused(refusal(
                    admit,
                    json,
                    "the patch does not parse",
                    &patch.diagnostics,
                    &patch_text,
                ));
            }
            if !patch.module.items.iter().any(Item::is_definition) {
                return Admitted::refused(refusal(
                    admit,
                    json,
                    "the patch holds no definitions",
                    &[],
                    "",
                ));
            }
            apply_patch(admit.module, &before.module, &patch_text, &patch.module)
        }
    };
    let after = parse(&candidate);
    let mut diagnostics = after.diagnostics.clone();
    let checked = wyrd_check::check_module(&after.module);
    diagnostics.extend(checked.diagnostics.iter().cloned());
    if !diagnostics.is_empty() {
        let what = if admit.patch.is_some() {
            "the module, patched, does not check"
        } else {
            "the module does not check"
        };
        return Admitted::refused(refusal(admit, json, what, &diagnostics, &candidate));
    }
    let changes = changes(admit, &before.module, &after.module, &log);
    // Each definition is recorded with the obligations the checker held it to (M25), and
    // what property tests found of its contract (M27).
    let mut report = wyrd_check::obligations::report(&after.module, &checked);
    crate::property::attach(&mut report, &after.module);
    if let Some(policies) = admit.policies {
        let facts = crate::policy::admission_facts(&report.summary(), admit.author);
        let refused = policies.refuse_admission(&facts);
        if let Some(first) = refused.first() {
            let what = format!(
                "policy `{}` ({}) refuses the admission: `{}`",
                first.policy,
                &first.hash[..12.min(first.hash.len())],
                first.rule
            );
            let diagnostic = wyrd_syntax::Diagnostic::error(
                wyrd_syntax::diagnostic::codes::POLICY_REFUSES_ADMISSION,
                format!("{what}; the remedy is a change to the code or to the policy"),
                wyrd_syntax::Span::new(0, 0),
            );
            return Admitted::refused(refusal(admit, json, &what, &[diagnostic], &candidate));
        }
    }
    accepted(
        admit,
        log,
        &after.module,
        &candidate,
        &changes,
        &report,
        json,
    )
}

/// A definition's obligations in a line, as `wyrd verify` states them.
fn obligations_of(report: &Report, item: &Item) -> Option<String> {
    let name = item.name()?;
    report
        .definitions
        .iter()
        .find(|definition| definition.name == name)
        .map(wyrd_check::obligations::Definition::line)
}

/// Each definition the admission is about, and what happens to it.
fn changes<'m>(admit: &Admit, before: &Module, after: &'m Module, log: &Log) -> Vec<Change<'m>> {
    let old = hashes(before);
    let patched: Option<BTreeSet<String>> = admit.patch.map(|(_, text)| {
        parse(&patch_source(text))
            .module
            .items
            .iter()
            .filter_map(|item| item.name().map(str::to_string))
            .collect()
    });
    let mut changes = Vec::new();
    for item in after.items.iter().filter(|item| item.is_definition()) {
        let Some(name) = item.name() else { continue };
        let hash = definition_hash(item).to_hex();
        let previous = old.get(name).cloned();
        let how = match &patched {
            Some(names) if !names.contains(name) => continue,
            Some(_) if previous.as_deref() == Some(hash.as_str()) => "unchanged",
            Some(_) if previous.is_some() => "replaced",
            Some(_) => "new",
            None if log.latest(&hash).is_some() => "unchanged",
            None => "adopted",
        };
        changes.push(Change {
            item,
            hash,
            replaces: previous.filter(|_| how == "replaced"),
            how,
        });
    }
    changes
}

fn accepted(
    admit: &Admit,
    mut log: Log,
    module: &Module,
    candidate: &str,
    changes: &[Change],
    report: &Report,
    json: bool,
) -> Admitted {
    let mut adding = Appending::to(&mut log);
    let instruction = admit.instruction.map(|(_, text)| adding.keep(text));
    let mut recorded = 0;
    for change in changes.iter().filter(|c| c.how != "unchanged") {
        let text = adding.keep(&format_item(change.item, 0));
        adding.admit(Admission {
            definition: change.hash.clone(),
            name: change.item.name().unwrap_or("_").to_string(),
            kind: change.item.kind().to_string(),
            module: module.name.dotted(),
            text,
            author: PrincipalRecord::of(admit.author),
            instruction: instruction.clone(),
            verification: verification(),
            obligations: obligations_of(report, change.item),
            how: if change.how == "adopted" {
                "adopted".to_string()
            } else {
                "patch".to_string()
            },
            replaces: change.replaces.clone(),
            at_ms: admit.at_ms,
        });
        recorded += 1;
    }
    let lines = adding.lines();
    let head = log.head();
    let store = (!lines.is_empty()).then(|| {
        if admit.store.is_some() {
            lines
        } else {
            format!("{MAGIC}\n{lines}")
        }
    });
    let changed_module = admit.patch.is_some() && candidate != admit.module;
    let written = if json {
        accepted_json(
            admit,
            changes,
            report,
            instruction.as_deref(),
            &head,
            recorded,
        )
    } else {
        accepted_text(
            admit,
            changes,
            report,
            instruction.as_deref(),
            &head,
            recorded,
        )
    };
    Admitted {
        report: written,
        failed: false,
        module: changed_module.then(|| candidate.to_string()),
        store,
    }
}

fn author_json(author: &Principal) -> Value {
    json!({ "chain": author.to_string(), "id": author.id().to_hex() })
}

fn accepted_json(
    admit: &Admit,
    changes: &[Change],
    report: &Report,
    instruction: Option<&str>,
    head: &str,
    recorded: usize,
) -> String {
    let definitions: Vec<Value> = changes
        .iter()
        .map(|c| {
            json!({
                "kind": c.item.kind(),
                "name": c.item.name(),
                "hash": c.hash,
                "change": c.how,
                "replaces": c.replaces,
                "obligations": obligations_of(report, c.item),
            })
        })
        .collect();
    json!({
        "schema": "wyrd.admit.v0",
        "status": "accepted",
        "module": admit.module_path,
        "patch": admit.patch.map(|(path, _)| path),
        "definitions": definitions,
        "recorded": recorded,
        "author": author_json(admit.author),
        "instruction": instruction,
        "verification": verification(),
        "store": { "head": head },
        "diagnostics": [],
    })
    .to_string()
}

fn accepted_text(
    admit: &Admit,
    changes: &[Change],
    report: &Report,
    instruction: Option<&str>,
    head: &str,
    recorded: usize,
) -> String {
    let mut out = String::new();
    let what = match admit.patch {
        Some((patch, _)) => format!("{patch} into {}", admit.module_path),
        None => format!("{} as it stands", admit.module_path),
    };
    let _ = writeln!(out, "✓ ACCEPTED  {what}");
    for change in changes {
        let how = match (&change.replaces, change.how) {
            (Some(old), _) => format!("replaces {}", &old[..8]),
            (None, "unchanged") => "unchanged: already on the record".to_string(),
            (None, how) => how.to_string(),
        };
        let _ = writeln!(
            out,
            "  {:<6} {:<20} {}  {how}",
            change.item.kind(),
            change.item.name().unwrap_or("_"),
            &change.hash[..8]
        );
    }
    let v = verification();
    let _ = writeln!(out, "  checked:      {}", v.checked.join(", "));
    let _ = writeln!(
        out,
        "  not checked:  {} (a type the change does not state is checked as it runs)",
        v.not_checked.join(", ")
    );
    for change in changes.iter().filter(|c| c.how != "unchanged") {
        if let Some(line) = obligations_of(report, change.item) {
            let _ = writeln!(
                out,
                "  obligations:  {}: {line}",
                change.item.name().unwrap_or("_")
            );
        }
    }
    let lineage = admit.author.lineage();
    let _ = writeln!(out, "  author:       {}", admit.author.link());
    if lineage.len() > 1 {
        let above: Vec<String> = lineage[..lineage.len() - 1]
            .iter()
            .rev()
            .map(|p| p.link().to_string())
            .collect();
        let _ = writeln!(out, "  for:          {}", above.join(", for "));
    }
    if let (Some(hash), Some((path, _))) = (instruction, admit.instruction) {
        let _ = writeln!(out, "  instruction:  {}  ({path})", &hash[..8]);
    }
    let _ = writeln!(
        out,
        "  recorded:     {}; store head {}",
        plural(recorded, "admission"),
        &head[..16]
    );
    out
}

fn refusal(
    admit: &Admit,
    json: bool,
    why: &str,
    diagnostics: &[Diagnostic],
    source: &str,
) -> String {
    if json {
        return json!({
            "schema": "wyrd.admit.v0",
            "status": "rejected",
            "module": admit.module_path,
            "patch": admit.patch.map(|(path, _)| path),
            "reason": why,
            "author": author_json(admit.author),
            "diagnostics": diagnostics,
        })
        .to_string();
    }
    let mut out = format!("✗ REJECTED  {why}; nothing was recorded or changed\n");
    out.push_str(&render(diagnostics, source));
    out
}

// --- `wyrd authors` ---------------------------------------------------------------

/// The names of module items an item mentions: in its body, and in the types it names.
fn mentions(item: &Item, items: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
    fn ty(t: &Type, items: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
        match t {
            Type::Named { path, args, .. } => {
                if let Some(first) = path.segments.first() {
                    if items.contains(first.text.as_str()) {
                        out.insert(first.text.clone());
                    }
                }
                for arg in args {
                    ty(arg, items, out);
                }
            }
            Type::Ref { inner, .. } => ty(inner, items, out),
        }
    }
    fn sig(s: &FnSig, items: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
        for param in &s.params {
            if let Some(t) = &param.ty {
                ty(t, items, out);
            }
        }
        if let Some(t) = &s.ret {
            ty(t, items, out);
        }
    }
    fn pattern(p: &Pattern, items: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
        if let Pattern::Ctor { path, args, .. } = p {
            if let Some(first) = path.segments.first() {
                if items.contains(first.text.as_str()) {
                    out.insert(first.text.clone());
                }
            }
            for arg in args {
                pattern(arg, items, out);
            }
        }
    }
    fn expr(e: &Expr, items: &BTreeSet<&str>, out: &mut BTreeSet<String>) {
        match e {
            Expr::Name { ident, .. } | Expr::Record { name: ident, .. }
                if items.contains(ident.text.as_str()) =>
            {
                out.insert(ident.text.clone());
            }
            Expr::Match { arms, .. } => {
                for arm in arms {
                    pattern(&arm.pattern, items, out);
                }
            }
            Expr::Closure { params, ret, .. } => {
                for param in params {
                    if let Some(t) = &param.ty {
                        ty(t, items, out);
                    }
                }
                if let Some(t) = ret {
                    ty(t, items, out);
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |child| expr(child, items, out));
    }
    match item {
        Item::Fn { sig: s, body, .. } => {
            sig(s, items, out);
            if let FnBody::Block { block } = body {
                block.for_each_expr(&mut |e| expr(e, items, out));
            }
        }
        Item::Struct { fields, .. } => {
            for field in fields {
                ty(&field.ty, items, out);
            }
        }
        Item::Enum { variants, .. } => {
            for variant in variants {
                for t in &variant.payload {
                    ty(t, items, out);
                }
            }
        }
        Item::Trait {
            methods: signatures,
            ..
        }
        | Item::Capability {
            operations: signatures,
            ..
        } => {
            for signature in signatures {
                sig(signature, items, out);
            }
        }
        Item::Use { .. } => {}
    }
}

/// The definitions `entry` reaches — itself, what it calls or refers to, the types it
/// names — and so on from each, in source order.
pub(crate) fn reachable<'m>(module: &'m Module, entry: &str) -> Vec<&'m Item> {
    let items: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
    let by_name: BTreeMap<&str, &Item> = module
        .items
        .iter()
        .filter_map(|item| Some((item.name()?, item)))
        .collect();
    let mut seen = BTreeSet::from([entry.to_string()]);
    let mut queue = vec![entry.to_string()];
    while let Some(name) = queue.pop() {
        let Some(item) = by_name.get(name.as_str()) else {
            continue;
        };
        let mut found = BTreeSet::new();
        mentions(item, &items, &mut found);
        for next in found {
            if seen.insert(next.clone()) {
                queue.push(next);
            }
        }
    }
    module
        .items
        .iter()
        .filter(|item| item.name().is_some_and(|name| seen.contains(name)))
        .collect()
}

/// `wyrd authors`: who wrote each definition reachable from `entry`, as the store
/// records it — or, with `by`, only those a link of whose author's chain `by` names.
#[must_use]
pub fn authors_report(
    path: &str,
    source: &str,
    entry: &str,
    by: Option<&str>,
    store: Option<&str>,
    json: bool,
) -> (String, bool) {
    let fail = |why: String, diagnostics: &[Diagnostic]| {
        if json {
            let value = json!({
                "schema": "wyrd.authors.v0",
                "file": path,
                "entry": entry,
                "error": why,
                "diagnostics": diagnostics,
            });
            return (value.to_string(), true);
        }
        (format!("{why}\n{}", render(diagnostics, source)), true)
    };
    let log = match store.map(Log::read) {
        None => Log::empty(),
        Some(Ok(log)) => log,
        Some(Err(broken)) => return fail(format!("the store is {broken}"), &[]),
    };
    let parsed = parse(source);
    if parsed.has_errors() {
        return fail(format!("{path} does not parse"), &parsed.diagnostics);
    }
    if !parsed.module.items.iter().any(|i| i.name() == Some(entry)) {
        return fail(format!("`{entry}` is not defined in {path}"), &[]);
    }
    let reached = reachable(&parsed.module, entry);
    let rows: Vec<(&Item, String, Option<&Admission>)> = reached
        .iter()
        .map(|item| {
            let hash = definition_hash(item).to_hex();
            let admission = log.latest(&hash);
            (*item, hash, admission)
        })
        .collect();
    let unrecorded = rows.iter().filter(|(_, _, a)| a.is_none()).count();
    let shown: Vec<&(&Item, String, Option<&Admission>)> = rows
        .iter()
        .filter(|(_, _, admission)| match by {
            None => true,
            Some(pattern) => admission.is_some_and(|a| {
                a.author
                    .principal()
                    .is_ok_and(|author| author.involves(pattern))
            }),
        })
        .collect();
    if json {
        let definitions: Vec<Value> = shown
            .iter()
            .map(|(item, hash, admission)| {
                json!({
                    "kind": item.kind(),
                    "name": item.name(),
                    "hash": hash,
                    "recorded": admission.is_some(),
                    "admission": admission,
                })
            })
            .collect();
        let value = json!({
            "schema": "wyrd.authors.v0",
            "file": path,
            "entry": entry,
            "by": by,
            "reachable": rows.len(),
            "unrecorded": unrecorded,
            "definitions": definitions,
            "store": { "head": log.head(), "entries": log.len() },
        });
        return (value.to_string(), false);
    }
    let heading = match by {
        None => format!(
            "{path}: {} reachable from {entry}",
            plural(rows.len(), "definition")
        ),
        Some(pattern) => format!(
            "{path}: {} of {} reachable from {entry} authored by {pattern}",
            shown.len(),
            rows.len()
        ),
    };
    (authors_text(&heading, &shown, unrecorded), false)
}

/// `wyrd authors` for a person: a line per definition, and what is not on the record.
fn authors_text(
    heading: &str,
    shown: &[&(&Item, String, Option<&Admission>)],
    unrecorded: usize,
) -> String {
    let mut out = format!("{heading}\n");
    for (item, hash, admission) in shown {
        let who = match admission {
            None => "not on the record".to_string(),
            Some(a) => {
                let mut who = a.author.chain.clone();
                if let Some(instruction) = &a.instruction {
                    let _ = write!(who, " · instruction {}", &instruction[..8]);
                }
                let _ = write!(who, " · {} · {}", a.how, utc(a.at_ms));
                if let Some(obligations) = &a.obligations {
                    let _ = write!(who, "\n{:<39}{obligations}", "");
                }
                who
            }
        };
        let _ = writeln!(
            out,
            "  {:<6} {:<20} {}  {who}",
            item.kind(),
            item.name().unwrap_or("_"),
            &hash[..8]
        );
    }
    if unrecorded > 0 {
        let _ = writeln!(
            out,
            "{} no admission on the record for its current hash: written or edited outside `wyrd admit`",
            if unrecorded == 1 {
                "1 reachable definition has".to_string()
            } else {
                format!("{unrecorded} reachable definitions have")
            }
        );
    }
    out
}

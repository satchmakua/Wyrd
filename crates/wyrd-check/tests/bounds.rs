//! Labels at declared boundaries as the checker sees them (§11.3, M33, ADR-0042): a
//! signature may bound the labels a parameter accepts and its result gives, and a value
//! whose declared labels pass a bound is advice (`W8004`), never a rejection.

use wyrd_check::{check_module, label_survey};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::{parse, Diagnostic, Severity};

/// A record with one labeled field, and a function that says its text carries no label.
const SITE: &str = "module m\n\nstruct Site { id: Str, name: Str @ {internal} }\n\n\
                    fn show(text: Str @ {}) -> Str {\n    text\n}\n\n";

/// The advice for `source`, which parses and which the checker does not reject.
fn advice(source: &str) -> Vec<Diagnostic> {
    let parsed = parse(source);
    assert!(
        parsed.diagnostics.is_empty(),
        "{source}\n{:#?}",
        parsed.diagnostics
    );
    let checked = check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "{source}\n{:#?}",
        checked.diagnostics
    );
    assert!(!checked.has_errors());
    checked.advisories
}

/// The text each piece of advice points at, in order.
fn at(source: &str) -> Vec<String> {
    advice(source)
        .iter()
        .map(|advice| advice.span.slice(source).to_string())
        .collect()
}

/// `source` with the first piece of advice's repair applied, a round at a time, until
/// there is none; and how many rounds that took.
fn converged(source: &str) -> (String, usize) {
    let mut source = source.to_string();
    for round in 0..12 {
        let advisories = advice(&source);
        let Some(first) = advisories.first() else {
            return (source, round);
        };
        let repair = first
            .repair
            .as_ref()
            .unwrap_or_else(|| panic!("no repair: {first:#?}"));
        source.replace_range(
            repair.span.start as usize..repair.span.end as usize,
            &repair.replacement,
        );
    }
    panic!("the repairs did not converge:\n{source}");
}

#[test]
fn a_fields_label_passing_a_parameters_bound_is_advice_with_the_edit_that_widens_it() {
    let source = format!("{SITE}fn main(site: Site) -> Str {{\n    show(site.name)\n}}\n");
    let advisories = advice(&source);
    assert_eq!(advisories.len(), 1, "{advisories:#?}");
    let advice = &advisories[0];
    assert_eq!(advice.code, codes::BOUND_PASSED);
    assert_eq!(advice.code, "W8004");
    assert_eq!(advice.severity, Severity::Warning);
    assert_eq!(advice.span.slice(&source), "site.name");
    assert_eq!(
        advice.message,
        "this argument is declared to carry `{internal}`, which the bound of `show`'s \
         parameter `text` does not admit (`@ {}`); advice: a run holds labels at its \
         sinks, not here"
    );
    // The repair law holds for advice too: the edit that widens the bound.
    let repair = advice.repair.as_ref().expect("a repair");
    assert_eq!(
        repair.description,
        "widen the bound of `text` to `@ {internal}`"
    );
    assert_eq!(repair.span.slice(&source), "{}");
    assert_eq!(repair.replacement, "{internal}");
    let (fixed, rounds) = converged(&source);
    assert_eq!(rounds, 1);
    assert!(
        fixed.contains("fn show(text: Str @ {internal}) -> Str"),
        "{fixed}"
    );
    // A field that declares no label carries none.
    let clean = format!("{SITE}fn main(site: Site) -> Str {{\n    show(site.id)\n}}\n");
    assert!(at(&clean).is_empty());
}

#[test]
fn advice_rejects_nothing_and_a_module_that_states_no_bound_gets_none() {
    let source = format!("{SITE}fn main(site: Site) -> Str {{\n    show(site.name)\n}}\n");
    let checked = check_module(&parse(&source).module);
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
    assert!(!checked.has_errors());
    assert_eq!(checked.advisories.len(), 1);
    // The same program with the bound taken out: nothing to pass, so nothing is said.
    let unbounded = source.replace("text: Str @ {}", "text: Str");
    assert!(advice(&unbounded).is_empty());
    // The programs that declare labels and state no bound are checked as they were.
    for example in ["labels.wy", "declassify.wy", "forecast.wy"] {
        let path = format!("{}/../../examples/{example}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect("the example");
        assert!(advice(&text).is_empty(), "{example}");
        assert!(label_survey(&parse(&text).module).bounds.is_empty());
    }
    // A value whose type the checker does not know declares nothing: it stays quiet.
    let untyped = format!("{SITE}fn main(site) -> Str {{\n    show(site.name)\n}}\n");
    assert!(advice(&untyped).is_empty());
}

#[test]
fn computing_joins_labels_and_a_branch_taken_on_labeled_data_carries_none() {
    let source = format!(
        "{SITE}fn main(site: Site) -> Str {{\n    \
         let joined = show(site.id ++ site.name)\n    \
         let counted = show(site.name.len().to_str())\n    \
         let chosen = show(if site.name == \"PDX\" {{ \"a\" }} else {{ \"b\" }})\n    \
         joined ++ counted ++ chosen\n}}\n"
    );
    // The third is the flow a run does not follow either (§11.3): no label, no advice.
    assert_eq!(
        at(&source),
        ["site.id ++ site.name", "site.name.len().to_str()"]
    );
}

#[test]
fn what_a_function_gives_back_is_held_to_the_bound_on_its_result() {
    let source = format!("{SITE}fn headline(site: Site) -> Str @ {{}} {{\n    site.name\n}}\n");
    let advisories = advice(&source);
    assert_eq!(advisories.len(), 1, "{advisories:#?}");
    assert_eq!(advisories[0].span.slice(&source), "site.name");
    assert_eq!(
        advisories[0].message,
        "what `headline` gives back here is declared to carry `{internal}`, which the \
         bound of its result does not admit (`@ {}`); advice: a run holds labels at its \
         sinks, not here"
    );
    let repair = advisories[0].repair.as_ref().expect("a repair");
    assert_eq!(
        repair.description,
        "widen the bound of `headline`'s result to `@ {internal}`"
    );
    assert_eq!(repair.span.slice(&source), "{}");
    assert!(converged(&source)
        .0
        .contains("fn headline(site: Site) -> Str @ {internal} {"));
    // Each way out is held to it: a `return`, and the last expression branch by branch.
    let source = format!(
        "{SITE}fn pick(site: Site, long: Bool, both: Bool) -> Str @ {{}} {{\n    \
         if both {{\n        return site.id ++ site.name\n    }}\n    \
         if long {{\n        site.name\n    }} else {{\n        site.id\n    }}\n}}\n"
    );
    assert_eq!(at(&source), ["site.id ++ site.name", "site.name"]);
    // A module whose only bound is on a result is walked all the same.
    let source = "module m\n\nstruct Site { id: Str, name: Str @ {internal} }\n\n\
                  fn headline(site: Site) -> Str @ {} {\n    site.name\n}\n";
    assert_eq!(at(source), ["site.name"]);
}

#[test]
fn a_signature_is_all_a_caller_is_told() {
    let source = format!(
        "{SITE}fn raw(site: Site) -> Str {{\n    site.name\n}}\n\n\
         fn named(site: Site) -> Str @ {{internal}} {{\n    site.name\n}}\n\n\
         fn main(site: Site) -> Str {{\n    \
         let unseen = show(raw(site))\n    \
         let seen = show(named(site))\n    \
         unseen ++ seen\n}}\n"
    );
    // `raw` states no bound, so nothing is declared of what it gives back beyond its
    // type: the checker is modular here, as it is for types, and says nothing.
    assert_eq!(at(&source), ["named(site)"]);
}

#[test]
fn a_bounded_parameter_carries_what_its_bound_admits() {
    let source = format!(
        "{SITE}fn relay(text: Str @ {{internal}}) -> Str {{\n    show(text)\n}}\n\n\
         fn quiet(text: Str @ {{}}) -> Str {{\n    show(text)\n}}\n"
    );
    let advisories = advice(&source);
    assert_eq!(advisories.len(), 1, "{advisories:#?}");
    assert_eq!(advisories[0].span.slice(&source), "text");
    assert!(
        advisories[0].message.contains("`{internal}`"),
        "{}",
        advisories[0].message
    );
    // A label the type places nowhere is on the whole value.
    let source = "module m\n\nfn leak(text: Str @ {secret}) -> Str @ {} {\n    text\n}\n";
    assert_eq!(at(source), ["text"]);
}

#[test]
fn a_bound_below_what_the_type_declares_says_the_rest_was_taken_off() {
    // The parameter's bound leaves out the label its type declares: inside, the name
    // is taken to carry none. The caller's value is what passes the bound.
    let source = format!(
        "{SITE}fn public_name(site: Site @ {{}}) -> Str @ {{}} {{\n    site.name\n}}\n\n\
         fn main(site: Site) -> Str {{\n    public_name(site)\n}}\n"
    );
    assert_eq!(at(&source), ["site"]);
    // A bound that admits one of two declared labels: that one still applies.
    let source = "module m\n\nstruct Person { name: Str @ {pii}, note: Str @ {internal} }\n\n\
                  fn both(p: Person @ {pii}) -> Str @ {pii} {\n    p.name ++ p.note\n}\n\n\
                  fn name(p: Person @ {pii}) -> Str @ {} {\n    p.name\n}\n";
    let advisories = advice(source);
    assert_eq!(advisories.len(), 1, "{advisories:#?}");
    assert_eq!(advisories[0].span.slice(source), "p.name");
    assert!(advisories[0].message.contains("carry `{pii}`"));
    // Passed on whole or given back whole, it carries what its bound admits and no
    // more: the label its type declares is not counted a second time.
    let source = format!(
        "{SITE}fn whole(site: Site @ {{}}) -> Str {{\n    site.id\n}}\n\n\
         fn pass(site: Site @ {{}}) -> Site @ {{}} {{\n    \
         let seen = whole(site)\n    site\n}}\n\n\
         fn again(site: Site @ {{}}) -> Str {{\n    whole(pass(site))\n}}\n"
    );
    assert!(at(&source).is_empty(), "{:#?}", at(&source));
}

#[test]
fn a_declassification_gives_exactly_the_labels_it_keeps() {
    let head = SITE.replace(
        "module m\n\n",
        "module m\n\nuse std.labels.{declassify}\n\n",
    );
    let source = format!(
        "{head}fn main(site: Site, d: Declassify) -> Str {{\n    \
         let clean = declassify(site.name, to: {{}}, using: d, reason: \"public\")\n    \
         let kept = declassify(site.name, to: {{internal}}, using: d, reason: \"as it was\")\n    \
         show(clean) ++ show(kept)\n}}\n"
    );
    assert_eq!(at(&source), ["kept"]);
    // A record declassified whole: the label its type declares was taken off, whatever
    // type the result is then said to have.
    let source = format!(
        "{head}fn scrub(site: Site, d: Declassify) -> Site @ {{}} {{\n    \
         let clean: Site = declassify(site, to: {{}}, using: d, reason: \"public\")\n    \
         clean\n}}\n\n\
         fn keep(site: Site, d: Declassify) -> Site @ {{}} {{\n    \
         let kept: Site = declassify(site, to: {{internal}}, using: d, reason: \"as it was\")\n    \
         kept\n}}\n"
    );
    assert_eq!(at(&source), ["kept"]);
}

#[test]
fn a_holder_holds_what_was_put_in_it() {
    let source = format!(
        "{SITE}fn show_all(items: List[Str] @ {{}}) -> Int {{\n    items.len()\n}}\n\n\
         fn maybe(item: Option[Str] @ {{}}) -> Bool {{\n    item.is_some()\n}}\n\n\
         fn whole(site: Site @ {{}}) -> Str {{\n    site.id\n}}\n\n\
         fn main(site: Site) -> Int {{\n    \
         let clean = show_all([site.id])\n    \
         let held = show_all([site.id, site.name])\n    \
         let some = maybe(Some(site.name))\n    \
         let made = whole(Site {{ id: \"a\", name: \"b\" }})\n    \
         clean + held\n}}\n"
    );
    // A record written in place carries what its type declares, whatever went in.
    assert_eq!(
        at(&source),
        [
            "[site.id, site.name]",
            "Some(site.name)",
            "Site { id: \"a\", name: \"b\" }"
        ]
    );
}

#[test]
fn a_method_that_moves_keeps_labels_and_one_that_asks_a_shape_adds_none() {
    let source = format!(
        "{SITE}fn main(site: Site) -> Str {{\n    \
         let names = [site.name]\n    \
         let first = show(names.get(0).unwrap())\n    \
         let count = show(names.len().to_str())\n    \
         let named = show(site.name.len().to_str())\n    \
         first ++ count ++ named\n}}\n"
    );
    // How many names there are is not computed from any name; how long a name is, is.
    assert_eq!(
        at(&source),
        ["names.get(0).unwrap()", "site.name.len().to_str()"]
    );
}

#[test]
fn a_var_carries_what_any_assignment_to_it_carries() {
    // Earlier or later: a `var` is followed without regard to order.
    let source = format!(
        "{SITE}fn main(site: Site) -> Str {{\n    \
         var text = site.id\n    \
         let early = show(text)\n    \
         text = site.name\n    \
         early ++ show(text)\n}}\n"
    );
    assert_eq!(at(&source), ["text", "text"]);
    // Built up in a loop, by assignment and by a method that changes it in place.
    let source = format!(
        "{SITE}fn roster(sites: List[Site]) -> Str @ {{}} {{\n    \
         var names = \"\"\n    \
         for site in sites {{\n        names = names ++ site.name ++ \"\\n\"\n    }}\n    \
         names\n}}\n\n\
         fn gather(sites: List[Site]) -> List[Str] @ {{}} {{\n    \
         var found = []\n    \
         for site in sites {{\n        found.push(site.name)\n    }}\n    \
         found\n}}\n\n\
         fn ids(sites: List[Site]) -> List[Str] @ {{}} {{\n    \
         var found = []\n    \
         for site in sites {{\n        found.push(site.id)\n    }}\n    \
         found\n}}\n"
    );
    assert_eq!(at(&source), ["names", "found"]);
    // A field assigned holds what was stored in it.
    let source = format!(
        "{SITE}struct Note {{ text: Str }}\n\n\
         fn stamp(site: Site) -> Note @ {{}} {{\n    \
         var note = Note {{ text: \"\" }}\n    \
         note.text = site.name\n    \
         note\n}}\n"
    );
    assert_eq!(at(&source), ["note"]);
}

#[test]
fn a_function_literal_is_walked_with_what_the_list_holds() {
    let source = format!(
        "{SITE}fn show_all(items: List[Str] @ {{}}) -> Int {{\n    items.len()\n}}\n\n\
         fn main(sites: List[Site]) -> Int {{\n    \
         let ids = show_all(sites.map(fn(s) {{ s.id }}))\n    \
         let names = show_all(sites.map(fn(s) {{ s.name }}))\n    \
         let picked = show_all(sites.filter(fn(s) {{ s.name == \"PDX\" }}).map(fn(s) {{ s.id }}))\n    \
         ids + names + picked\n}}\n"
    );
    // What `filter` kept was decided by the names, so the list carries their label, as
    // in a run.
    assert_eq!(
        at(&source),
        [
            "sites.map(fn(s) { s.name })",
            "sites.filter(fn(s) { s.name == \"PDX\" }).map(fn(s) { s.id })"
        ]
    );
}

#[test]
fn what_a_function_literal_gives_back_is_its_own_and_not_the_functions() {
    // A `return` or a `?` inside a literal leaves the literal, as in a run: only what
    // `count` itself gives back is held to the bound on `count`'s result, and the
    // length of a list carries nothing its items do.
    let source = format!(
        "{SITE}fn find(site: Site) -> Result[Str, Str] @ {{internal}} {{\n    \
         Ok(site.name)\n}}\n\n\
         fn count(sites: List[Site]) -> Int @ {{}} {{\n    \
         let last = sites.map(fn(s) {{ s.name }})\n    \
         let returned = sites.map(fn(s) {{ return s.name }})\n    \
         let passed = sites.map(fn(s) {{ find(s)? }})\n    \
         last.len() + returned.len() + passed.len()\n}}\n"
    );
    assert!(advice(&source).is_empty(), "{:#?}", advice(&source));
    // What it gave back that way is its result all the same: the list holds it.
    let source = format!(
        "{SITE}fn find(site: Site) -> Result[Str, Str] @ {{internal}} {{\n    \
         Ok(site.name)\n}}\n\n\
         fn returned(sites: List[Site]) -> List[Str] @ {{}} {{\n    \
         sites.map(fn(s) {{ return s.name }})\n}}\n\n\
         fn passed(sites: List[Site]) -> List[Str] @ {{}} {{\n    \
         sites.map(fn(s) {{\n        let found = find(s)?\n        \"seen\"\n    }})\n}}\n\n\
         fn ids(sites: List[Site]) -> List[Str] @ {{}} {{\n    \
         sites.map(fn(s) {{ return s.id }})\n}}\n"
    );
    assert_eq!(
        at(&source),
        [
            "sites.map(fn(s) { return s.name })",
            "sites.map(fn(s) {\n        let found = find(s)?\n        \"seen\"\n    })"
        ]
    );
}

#[test]
fn an_operation_of_a_declared_capability_is_held_to_its_bounds() {
    let source = format!(
        "{SITE}capability Outbox {{ fn send(self, text: Str @ {{}}) -> Str uses {{ io.net }} }}\n\n\
         capability Vault {{ fn secret(self) -> Str @ {{secret}} uses {{ io.net }} }}\n\n\
         fn main(site: Site, outbox: Outbox, vault: Vault) -> Str uses {{ io.net }} {{\n    \
         let sent = outbox.send(site.name)\n    \
         sent ++ show(vault.secret())\n}}\n"
    );
    let advisories = advice(&source);
    let places: Vec<&str> = advisories.iter().map(|a| a.span.slice(&source)).collect();
    assert_eq!(places, ["site.name", "vault.secret()"]);
    assert!(
        advisories[0]
            .message
            .contains("the bound of `Outbox.send`'s parameter `text`"),
        "{}",
        advisories[0].message
    );
    assert!(advisories[1].message.contains("carry `{secret}`"));
    // An operation's bound is enough for the module to be walked.
    let source = "module m\n\nstruct Site { id: Str, name: Str @ {internal} }\n\n\
                  capability Outbox { fn send(self, text: Str @ {}) -> Str uses { io.net } }\n\n\
                  fn main(site: Site, outbox: Outbox) -> Str uses { io.net } {\n    \
                  outbox.send(site.name)\n}\n";
    assert_eq!(at(source), ["site.name"]);
}

#[test]
fn what_a_question_mark_passes_up_is_given_back_too() {
    let source = format!(
        "{SITE}fn load(fs: Fs, site: Site) -> Result[Str, Str] @ {{}} uses {{ io.fs.read }} {{\n    \
         let text = fs.read(site.name)?\n    \
         Ok(text)\n}}\n"
    );
    // An answer can hold what was asked, so it carries those labels; and an `Err` goes
    // back to the caller as it is.
    assert_eq!(at(&source), ["fs.read(site.name)", "Ok(text)"]);
}

#[test]
fn the_repairs_converge_bound_by_bound() {
    let source = "module m\n\nstruct Site { id: Str, name: Str @ {internal} }\n\n\
                  fn a(text: Str @ {}) -> Str @ {} {\n    b(text)\n}\n\n\
                  fn b(text: Str @ {}) -> Str @ {} {\n    text\n}\n\n\
                  fn main(site: Site) -> Str {\n    a(site.name)\n}\n";
    // One bound a round, each widening showing the next place the label goes.
    let (fixed, rounds) = converged(source);
    assert_eq!(rounds, 4, "{fixed}");
    assert!(
        fixed.contains("fn a(text: Str @ {internal}) -> Str @ {internal} {"),
        "{fixed}"
    );
    assert!(
        fixed.contains("fn b(text: Str @ {internal}) -> Str @ {internal} {"),
        "{fixed}"
    );
}

#[test]
fn a_widened_bound_keeps_what_was_written_and_adds_in_name_order() {
    let source =
        "module m\n\nstruct Person { name: Str @ {pii}, city: Str @ {internal}, note: Str @ {secret} }\n\n\
         fn show(text: Str @ {secret, audit}) -> Str {\n    text\n}\n\n\
         fn main(p: Person) -> Str {\n    show(p.name ++ p.city ++ p.note)\n}\n";
    let advisories = advice(source);
    assert_eq!(advisories.len(), 1, "{advisories:#?}");
    assert!(
        advisories[0].message.contains(
            "declared to carry `{internal, pii}`, which the bound of `show`'s parameter \
             `text` does not admit (`@ {secret, audit}`)"
        ),
        "{}",
        advisories[0].message
    );
    let repair = advisories[0].repair.as_ref().expect("a repair");
    assert_eq!(repair.span.slice(source), "{secret, audit}");
    assert_eq!(repair.replacement, "{secret, audit, internal, pii}");
}

#[test]
fn the_survey_lists_fields_bounds_declassifications_and_sinks() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bounds.wy");
    let source = std::fs::read_to_string(path).expect("the example");
    let survey = label_survey(&parse(&source).module);
    let fields: Vec<_> = survey
        .fields
        .iter()
        .map(|f| (f.record.as_str(), f.field.as_str(), f.labels.join(",")))
        .collect();
    assert_eq!(fields, [("Site", "name", "internal".to_string())]);
    let bounds: Vec<_> = survey
        .bounds
        .iter()
        .map(|b| {
            (
                b.definition.as_str(),
                b.parameter.as_deref(),
                b.labels.join(","),
            )
        })
        .collect();
    assert_eq!(
        bounds,
        [
            ("roster", None, "internal".to_string()),
            ("publish", Some("text"), String::new())
        ]
    );
    assert_eq!(survey.declassifications.len(), 1);
    assert_eq!(survey.declassifications[0].definition, "main");
    assert_eq!(survey.declassifications[0].to, Some(Vec::new()));
    // The one write: given what `publish`'s bound says, no declared label arrives.
    let sinks: Vec<_> = survey
        .sinks
        .iter()
        .map(|s| {
            (
                s.definition.as_str(),
                s.capability.as_str(),
                s.operation.as_str(),
                s.labels.join(","),
            )
        })
        .collect();
    assert_eq!(sinks, [("publish", "Fs", "write", String::new())]);
    // The advice is the place the bound does not hold, and its repair says what the
    // write is then seen to carry.
    assert_eq!(survey.advisories.len(), 1);
    assert_eq!(survey.advisories, advice(&source));
    assert_eq!(survey.advisories[0].span.slice(&source), "names");
    let (fixed, rounds) = converged(&source);
    assert_eq!(rounds, 1);
    let survey = label_survey(&parse(&fixed).module);
    assert!(survey.advisories.is_empty());
    assert_eq!(survey.sinks[0].labels, ["internal"]);
}

#[test]
fn a_bound_on_an_operation_or_a_trait_method_is_named_by_its_owner() {
    let source = "module m\n\n\
                  capability Outbox { fn send(self, text: Str @ {}) -> Str @ {receipt} uses { io.net } }\n\n\
                  trait Summary { fn brief(self, of: Str @ {internal}) -> Str @ {} }\n";
    let survey = label_survey(&parse(source).module);
    let bounds: Vec<_> = survey
        .bounds
        .iter()
        .map(|b| {
            (
                b.definition.as_str(),
                b.parameter.as_deref(),
                b.labels.join(","),
            )
        })
        .collect();
    assert_eq!(
        bounds,
        [
            ("Outbox.send", Some("text"), String::new()),
            ("Outbox.send", None, "receipt".to_string()),
            ("Summary.brief", Some("of"), "internal".to_string()),
            ("Summary.brief", None, String::new()),
        ]
    );
    // Where each is: the braces, which is what a repair replaces.
    assert_eq!(survey.bounds[1].span.slice(source), "{receipt}");
}

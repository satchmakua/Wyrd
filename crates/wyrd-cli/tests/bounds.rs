//! Labels at declared boundaries (M33, ADR-0042), end to end, against the built binary
//! in a directory of its own.
//!
//! What it holds the toolchain to: `wyrd check` reports a value whose declared labels
//! pass a bound as advice, after the diagnostics, and does not fail for it; a bound
//! changes nothing a run does; what the checker sees a value carry is what a run puts
//! on it, form by form, except where it is known to say more or to say nothing; and
//! `wyrd audit` lists what a module declares of labels, the sinks its entry point
//! reaches, and, under the flags given, where each label is cleared.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

/// The example, as the repository has it.
const EXAMPLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/bounds.wy"
));

/// A directory laid out as the repository is, holding the example and its data.
fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).expect("create the sandbox");
    fs::create_dir_all(dir.join("out")).expect("create its output directory");
    fs::write(
        dir.join("examples/data/sites.txt"),
        "PDX,Portland\nSEA,Seattle\n",
    )
    .expect("its data");
    fs::write(dir.join("examples/bounds.wy"), EXAMPLE).expect("its program");
    dir
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run wyrd")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| panic!("{why}: {}", stdout(out)))
}

/// `source` with a repair applied.
fn repaired(source: &str, repair: &Value) -> String {
    let at = |key: &str| usize::try_from(repair["span"][key].as_u64().unwrap()).unwrap();
    let mut fixed = source.to_string();
    fixed.replace_range(
        at("start")..at("end"),
        repair["replacement"].as_str().unwrap(),
    );
    fixed
}

/// The grants every run and audit of the example here is given.
const GRANTED: [&str; 6] = [
    "--grant",
    "fs.read=examples/data",
    "--grant",
    "fs.write=out",
    "--grant",
    "declassify=internal",
];

fn with<'a>(args: &[&'a str], more: &[&'a str]) -> Vec<&'a str> {
    let mut all = args.to_vec();
    all.extend(more);
    all
}

#[test]
fn check_reports_advice_after_the_diagnostics_and_does_not_fail_for_it() {
    let dir = sandbox("bounds-check");
    let out = wyrd(&dir, &["check", "examples/bounds.wy"]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.starts_with(
            "warning[W8004]: this argument is declared to carry `{internal}`, which the bound \
             of `publish`'s parameter `text` does not admit (`@ {}`); advice: a run holds \
             labels at its sinks, not here\n  --> 64:39\n  repair: widen the bound of `text` \
             to `@ {internal}`\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "\nexamples/bounds.wy: ok, nothing rejected; advice at 1 place (1 with a \
             machine-applicable repair)\n"
        ),
        "{text}"
    );

    // The JSON face: the advice is under its own key, and the check is `ok`.
    let out = wyrd(&dir, &["--json", "check", "examples/bounds.wy"]);
    assert_eq!(out.status.code(), Some(0));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.check.v0");
    assert_eq!(report["ok"], true);
    assert_eq!(report["diagnostics"], json!([]));
    assert_eq!(report["with_repair"], 0);
    let advisories = report["advisories"].as_array().expect("the advice");
    assert_eq!(advisories.len(), 1, "{report}");
    let advice = &advisories[0];
    assert_eq!(advice["code"], "W8004");
    assert_eq!(advice["severity"], "warning");
    assert_eq!(
        advice["repair"]["description"],
        "widen the bound of `text` to `@ {internal}`"
    );
    // It round-trips, as every face does.
    let again: Value = serde_json::from_str(&report.to_string()).unwrap();
    assert_eq!(again, report);

    // The repair, applied: nothing left to say, and the report is the one a program
    // with no advice has always had, with no key for it.
    fs::write(
        dir.join("examples/bounds.wy"),
        repaired(EXAMPLE, &advice["repair"]),
    )
    .unwrap();
    let out = wyrd(&dir, &["check", "examples/bounds.wy"]);
    assert!(
        stdout(&out).starts_with("examples/bounds.wy: ok, no diagnostics\n"),
        "{}",
        stdout(&out)
    );
    let report = json_of(&wyrd(&dir, &["--json", "check", "examples/bounds.wy"]));
    assert!(report.get("advisories").is_none(), "{report}");
}

#[test]
fn advice_is_reported_beside_a_rejection_and_only_the_rejection_fails_the_check() {
    let dir = sandbox("bounds-rejected");
    // The example, with a name nothing defines: a rejection, and the advice as before.
    let broken = EXAMPLE.replace("    count\n}", "    nowhere\n}");
    assert_ne!(broken, EXAMPLE);
    fs::write(dir.join("examples/bounds.wy"), &broken).unwrap();
    let out = wyrd(&dir, &["check", "examples/bounds.wy"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    let (error, warning) = (
        text.find("error[").expect("the rejection"),
        text.find("warning[W8004]").expect("the advice"),
    );
    assert!(error < warning, "{text}");
    assert!(
        text.contains("examples/bounds.wy: 1 diagnostic (")
            && text.contains("); advice at 1 place ("),
        "{text}"
    );
    let report = json_of(&wyrd(&dir, &["--json", "check", "examples/bounds.wy"]));
    assert_eq!(report["ok"], false);
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(report["diagnostics"][0]["severity"], "error");
    assert_eq!(report["advisories"].as_array().unwrap().len(), 1);
}

/// The example with every bound taken out, its labeled field left as it is.
fn unbounded() -> String {
    let plain = EXAMPLE
        .replace("-> Str @ {internal} {", "-> Str {")
        .replace("text: Str @ {}", "text: Str");
    assert!(!plain.contains("@ {}") && plain.contains("@ {internal} }"));
    plain
}

/// Every value held under `key`, anywhere in `value`.
fn under<'a>(value: &'a Value, key: &str, found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            for (name, inner) in map {
                if name == key {
                    found.push(inner);
                }
                under(inner, key, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|inner| under(inner, key, found)),
        _ => {}
    }
}

#[test]
fn a_tree_names_a_bound_only_where_one_is_written() {
    // `wyrd parse --json` (`wyrd.parse.v0`) gained two keys, and only where a bound is:
    // a signature that writes none serializes as it did before there were bounds.
    let dir = sandbox("bounds-parse");
    fs::write(dir.join("examples/plain.wy"), unbounded()).unwrap();
    let tree = |file: &str| {
        let out = wyrd(&dir, &["--json", "parse", file]);
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
        let tree = json_of(&out);
        assert_eq!(tree["schema"], "wyrd.parse.v0");
        let again: Value = serde_json::from_str(&tree.to_string()).unwrap();
        assert_eq!(again, tree);
        tree
    };
    let bounded = tree("examples/bounds.wy");
    let (mut on_parameters, mut on_results) = (Vec::new(), Vec::new());
    under(&bounded, "bound", &mut on_parameters);
    under(&bounded, "gives", &mut on_results);
    // `publish`'s `text: Str @ {}`, and `roster`'s `-> Str @ {internal}`.
    let [text] = on_parameters.as_slice() else {
        panic!("one bounded parameter: {on_parameters:?}");
    };
    assert_eq!(text["labels"], json!([]));
    let [roster] = on_results.as_slice() else {
        panic!("one bounded result: {on_results:?}");
    };
    assert_eq!(roster["labels"][0]["text"], "internal");
    // The braces, which a repair replaces.
    let span =
        |bound: &Value, key: &str| usize::try_from(bound["span"][key].as_u64().unwrap()).unwrap();
    assert_eq!(&EXAMPLE[span(text, "start")..span(text, "end")], "{}");
    assert_eq!(
        &EXAMPLE[span(roster, "start")..span(roster, "end")],
        "{internal}"
    );

    let plain = tree("examples/plain.wy");
    let mut found = Vec::new();
    under(&plain, "bound", &mut found);
    under(&plain, "gives", &mut found);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_bound_changes_nothing_a_run_does_and_advice_refuses_no_admission() {
    let dir = sandbox("bounds-run");
    // The same program with every bound taken out.
    fs::write(dir.join("examples/plain.wy"), unbounded()).unwrap();
    let run = |file: &str| {
        let _ = fs::remove_dir_all(dir.join("out"));
        fs::create_dir_all(dir.join("out")).unwrap();
        let out = wyrd(
            &dir,
            &with(&["--json", "run", file, "--no-ledger"], &GRANTED),
        );
        let report = json_of(&out);
        let written = fs::read_to_string(dir.join("out/site-count.txt")).ok();
        (
            out.status.code(),
            report["code"].clone(),
            report["flow"].clone(),
            written,
            dir.join("out/site-names.txt").exists(),
        )
    };
    let bounded = run("examples/bounds.wy");
    // The run holds the label where it always did: at the write.
    assert_eq!(bounded.0, Some(1));
    assert_eq!(bounded.1, "W8001");
    assert_eq!(bounded.2["labels"], json!(["internal"]));
    assert_eq!(bounded.2["place"], "fs:out/site-names.txt");
    assert_eq!(bounded.3.as_deref(), Some("2 sites"));
    assert!(!bounded.4);
    assert_eq!(run("examples/plain.wy"), bounded);

    // Cleared, it runs to its end, the bound and the advice notwithstanding.
    let out = wyrd(
        &dir,
        &with(
            &with(&["run", "examples/bounds.wy", "--no-ledger"], &GRANTED),
            &["--clear", "internal=fs:out"],
        ),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(
        fs::read_to_string(dir.join("out/site-names.txt")).unwrap(),
        "Portland\nSeattle\n"
    );

    // Admission refuses what the checker rejects. Advice is not that.
    let out = wyrd(
        &dir,
        &[
            "--json",
            "admit",
            "examples/bounds.wy",
            "--author",
            "human:satchel",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(json_of(&out)["schema"], "wyrd.admit.v0");
}

/// What every form below is computed from: a record with labeled fields, one holding
/// another, a list holding a labeled item, and a function with and without a bound.
const FLOWS: &str = r#"module flows

use std.labels.{declassify}

struct Secret { text: Str @ {s}, n: Int @ {s}, open: Str }

struct Pair { secret: Secret, note: Str @ {p} }

enum Shape { Dot, Tag(Str) }

fn hidden(secret: Secret) -> Str {
    secret.text
}

fn stated(secret: Secret) -> Str @ {s} {
    secret.text
}

fn scrubbed(secret: Secret @ {}) -> Secret @ {} {
    secret
}

fn main(d: Declassify) -> RET @ {} {
    let secret = Secret { text: "alpha beta", n: 1, open: "o" }
    let pair = Pair { secret: secret, note: "n" }
    let both = ["open", secret.text]
BODY
}
"#;

/// A form: its name, the type of what it gives, its lines, the labels the checker sees
/// on it, and the labels a run puts on it.
type Form = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static str,
);

/// Computing, branching, and records.
const COMPUTED: &[Form] = &[
    ("field", "Str", &["secret.text"], "s", "s"),
    ("clean_field", "Str", &["secret.open"], "", ""),
    ("concat", "Str", &[r#""x" ++ secret.text"#], "s", "s"),
    ("arithmetic", "Int", &["secret.n + 1"], "s", "s"),
    (
        "comparison",
        "Bool",
        &[r#"secret.text == "alpha beta""#],
        "s",
        "s",
    ),
    ("negation", "Int", &["(-secret.n)"], "s", "s"),
    ("method_reads", "Str", &["secret.text.upper()"], "s", "s"),
    ("to_str", "Str", &["secret.n.to_str()"], "s", "s"),
    ("prelude_fn", "Str", &["json.stringify(both)"], "s", "s"),
    (
        "nested_field",
        "Str",
        &["pair.secret.text ++ pair.note"],
        "p,s",
        "p,s",
    ),
    ("nested_clean", "Str", &["pair.secret.open"], "", ""),
    ("whole_record", "Secret", &["secret"], "s", "s"),
    ("record_holds", "Pair", &["pair"], "p,s", "p,s"),
    (
        "branch",
        "Str",
        &[r#"if secret.n == 1 { "one" } else { "other" }"#],
        "",
        "",
    ),
    (
        "branch_value",
        "Str",
        &[r#"if both.len() == 2 { secret.text } else { "none" }"#],
        "s",
        "s",
    ),
    (
        "match_takes_out",
        "Str",
        &[
            "match Some(secret.text) {",
            "    Some(x) -> x",
            r#"    None -> """#,
            "}",
        ],
        "s",
        "s",
    ),
    (
        "match_on_secret",
        "Str",
        &[
            "match Some(secret.n) {",
            r#"    Some(n) -> "has""#,
            r#"    None -> "none""#,
            "}",
        ],
        "",
        "",
    ),
    ("stated_result", "Str", &["stated(secret)"], "s", "s"),
    (
        "declassified",
        "Str",
        &[r#"declassify(secret.text, to: {}, using: d, reason: "public")"#],
        "",
        "",
    ),
    (
        "declassified_part",
        "Str",
        &[r#"declassify(pair.secret.text ++ pair.note, to: {p}, using: d, reason: "one off")"#],
        "p",
        "p",
    ),
    (
        "declassified_record",
        "Secret",
        &[
            r#"let clean: Secret = declassify(secret, to: {}, using: d, reason: "public")"#,
            "clean",
        ],
        "",
        "",
    ),
    (
        "declassified_record_kept",
        "Pair",
        &[
            r#"let kept: Pair = declassify(pair, to: {p}, using: d, reason: "one off")"#,
            "kept",
        ],
        "p",
        "p",
    ),
    (
        "bounded_result_record",
        "Secret",
        &[r#"scrubbed(declassify(secret, to: {}, using: d, reason: "public"))"#],
        "",
        "",
    ),
    (
        "err_passed_up",
        "Result[Str, Str]",
        &["let seen = Err(secret.text)?", r#"Ok("clean")"#],
        "s",
        "s",
    ),
    (
        "none_passed_up",
        "Option[Str]",
        &[
            "let items = [secret.text]",
            "let seen = items.get(5)?",
            r#"Some("clean")"#,
        ],
        "",
        "",
    ),
    ("variant", "Shape", &["Shape.Tag(secret.text)"], "s", "s"),
    ("literal", "Str", &[r#""plain""#], "", ""),
];

/// Holders, the methods that move, and function literals.
const MOVED: &[Form] = &[
    ("list_literal", "List[Str]", &["both"], "s", "s"),
    ("list_get", "Str", &["both.get(1).unwrap()"], "s", "s"),
    ("list_len", "Int", &["both.len()"], "", ""),
    (
        "list_contains",
        "Bool",
        &[r#"both.contains("open")"#],
        "s",
        "s",
    ),
    (
        "split_len",
        "Int",
        &[r#"secret.text.split(" ").len()"#],
        "s",
        "s",
    ),
    ("option", "Option[Str]", &["Some(secret.text)"], "s", "s"),
    (
        "option_is_some",
        "Bool",
        &["Some(secret.text).is_some()"],
        "",
        "",
    ),
    (
        "unwrap_or",
        "Str",
        &["both.get(5).unwrap_or(secret.text)"],
        "s",
        "s",
    ),
    (
        "labeled_index",
        "Str",
        &[r#"["a", "b"].get(secret.n).unwrap()"#],
        "s",
        "s",
    ),
    (
        "list_concat",
        "List[Str]",
        &[r#"["a"] ++ [secret.text]"#],
        "s",
        "s",
    ),
    ("joined", "Str", &[r#"both.join(",")"#], "s", "s"),
    (
        "sorted_copy",
        "Str",
        &["both.sorted().first().unwrap()"],
        "s",
        "s",
    ),
    (
        "mapped",
        "List[Str]",
        &["both.map(fn(w) { w.upper() })"],
        "s",
        "s",
    ),
    (
        "mapped_clean",
        "List[Int]",
        &["both.map(fn(w) { 1 })"],
        "",
        "",
    ),
    (
        "filtered_len",
        "Int",
        &["both.filter(fn(w) { w.len() > 4 }).len()"],
        "s",
        "s",
    ),
    (
        "filter_by_clean",
        "Int",
        &["both.filter(fn(w) { true }).len()"],
        "",
        "",
    ),
    (
        "all",
        "Bool",
        &["both.all(fn(w) { w.len() > 0 })"],
        "s",
        "s",
    ),
    (
        "sorted_by",
        "List[Str]",
        &["both.sorted_by(fn(w) { w.len() })"],
        "s",
        "s",
    ),
    (
        "literal_returns",
        "List[Str]",
        &["both.map(fn(w) { return w.upper() })"],
        "s",
        "s",
    ),
    (
        "literal_returns_len",
        "Int",
        &["both.map(fn(w) { return w.upper() }).len()"],
        "",
        "",
    ),
    (
        "literal_returns_early",
        "List[Str]",
        &[
            "both.map(fn(w) {",
            r#"    if w != "open" {"#,
            "        return w",
            "    }",
            r#"    "x""#,
            "})",
        ],
        "s",
        "s",
    ),
    (
        "literal_passes_up",
        "List[Result[Str, Str]]",
        &[
            "both.map(fn(w) {",
            "    let seen = Err(w)?",
            r#"    Ok("clean")"#,
            "})",
        ],
        "s",
        "s",
    ),
];

/// Variables, loops, and the methods that change a collection in place.
const CHANGED: &[Form] = &[
    (
        "map_key",
        "Int",
        &[
            "var keyed = Map.new()",
            "keyed.set(secret.text, 1)",
            "keyed.len()",
        ],
        "s",
        "s",
    ),
    (
        "map_entries",
        "List[List[Str]]",
        &[
            "var held = Map.new()",
            r#"held.set("k", secret.text)"#,
            "held.entries()",
        ],
        "s",
        "s",
    ),
    (
        "map_values",
        "List[Str]",
        &[
            "var held = Map.new()",
            r#"held.set("k", secret.text)"#,
            "held.values()",
        ],
        "s",
        "s",
    ),
    (
        "placed",
        "Str",
        &[
            r#"var placed = ["a", "b"]"#,
            r#"placed.set(secret.n, "c")"#,
            "placed.get(0).unwrap()",
        ],
        "s",
        "s",
    ),
    (
        "inserted_at",
        "Str",
        &[
            r#"var placed = ["a", "b"]"#,
            r#"placed.insert(secret.n, "c")"#,
            "placed.get(0).unwrap()",
        ],
        "s",
        "s",
    ),
    (
        "removed",
        "Str",
        &[r#"var items = ["a", "b"]"#, "items.remove(secret.n)"],
        "s",
        "s",
    ),
    (
        "sorted_in_place",
        "Str",
        &[
            r#"var items = ["b", secret.text]"#,
            "items.sort()",
            "items.get(0).unwrap()",
        ],
        "s",
        "s",
    ),
    (
        "extended",
        "List[Str]",
        &[
            r#"var items = ["a"]"#,
            "items.extend([secret.text])",
            "items",
        ],
        "s",
        "s",
    ),
    (
        "popped",
        "Option[Str]",
        &[r#"var items = ["a", secret.text]"#, "items.pop()"],
        "s",
        "s",
    ),
    (
        "looped",
        "Str",
        &[
            r#"var looped = """#,
            "for word in both {",
            r#"    if word != "open" {"#,
            "        looped = looped ++ word",
            "    }",
            "}",
            "looped",
        ],
        "s",
        "s",
    ),
    (
        "compound",
        "Int",
        &["var total = 0", "total += secret.n", "total"],
        "s",
        "s",
    ),
    (
        "field_assigned",
        "Str",
        &[
            r#"var copy = Secret { text: "t", n: 0, open: "o" }"#,
            "copy.open = secret.text",
            "copy.open",
        ],
        "s",
        "s",
    ),
    (
        "while_loop",
        "Int",
        &[
            "var i = 0",
            "var total = 0",
            "while i < 2 {",
            "    total = total + secret.n",
            "    i = i + 1",
            "}",
            "total",
        ],
        "s",
        "s",
    ),
];

/// Where the checker says more than a run carries: it does not know which item of a
/// collection is which, which assignment came last, where an `any` stopped, or which
/// side of a `Result` holds what it holds.
const SAYS_MORE: &[Form] = &[
    ("list_first", "Str", &["both.first().unwrap()"], "s", ""),
    (
        "ok_passed_over",
        "Result[Int, Str]",
        &["let text = Ok(secret.text)?", "Ok(1)"],
        "s",
        "",
    ),
    (
        "map_other_value",
        "Int",
        &[
            "var held = Map.new()",
            r#"held.set("k", secret.n)"#,
            r#"held.set("j", 7)"#,
            r#"held.get("j").unwrap()"#,
        ],
        "s",
        "",
    ),
    (
        "map_keys",
        "List[Str]",
        &[
            "var held = Map.new()",
            r#"held.set("k", secret.text)"#,
            "held.keys()",
        ],
        "s",
        "",
    ),
    (
        "pushed_other",
        "Str",
        &[
            "var pushed = []",
            r#"pushed.push("open")"#,
            "pushed.push(secret.text)",
            "pushed.get(0).unwrap()",
        ],
        "s",
        "",
    ),
    (
        "any_stops_early",
        "Bool",
        &[r#"both.any(fn(w) { w == "open" })"#],
        "s",
        "",
    ),
    (
        "reassigned",
        "Str",
        &["var text = secret.text", r#"text = "clean""#, "text"],
        "s",
        "",
    ),
];

/// Where the checker says nothing and a run carries a label: what a function with no
/// bound on its result gives back, and what a function called as a value does.
const NOT_SEEN: &[Form] = &[
    ("hidden_result", "Str", &["hidden(secret)"], "", "s"),
    (
        "literal_called",
        "Str",
        &[r#"let f = fn(x) { x ++ "!" }"#, "f(secret.text)"],
        "",
        "s",
    ),
];

/// Every label anywhere in a value, as `wyrd run --json` writes one.
fn labels_in(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (key, inner) in fields {
                match (key.as_str(), inner) {
                    ("labels", Value::Array(labels)) => {
                        found.extend(labels.iter().filter_map(Value::as_str).map(String::from));
                    }
                    _ => labels_in(inner, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| labels_in(item, found)),
        _ => {}
    }
}

/// The labels the checker sees on what `main` gives back, and the labels a run puts on
/// it. `main`'s result is bounded `@ {}`, so the advice names every label seen.
fn seen_and_carried(dir: &Path, form: &Form) -> (String, String) {
    let (name, gives, lines, _, _) = form;
    let body: Vec<String> = lines.iter().map(|line| format!("    {line}")).collect();
    let source = FLOWS
        .replace("RET", gives)
        .replace("BODY", &body.join("\n"));
    fs::write(dir.join("flows.wy"), source).unwrap();
    let checked = json_of(&wyrd(dir, &["--json", "check", "flows.wy"]));
    assert_eq!(checked["diagnostics"], json!([]), "{name}: {checked}");
    let mut seen = BTreeSet::new();
    for advice in checked["advisories"].as_array().into_iter().flatten() {
        let message = advice["message"].as_str().unwrap();
        assert!(
            message.starts_with("what `main` gives back here"),
            "{name}: {message}"
        );
        let widened = advice["repair"]["replacement"].as_str().unwrap();
        let inside = widened.trim_start_matches('{').trim_end_matches('}');
        seen.extend(
            inside
                .split(", ")
                .filter(|label| !label.is_empty())
                .map(String::from),
        );
    }
    let args = [
        "--json",
        "run",
        "flows.wy",
        "--no-ledger",
        "--grant",
        "declassify=s",
        "--grant",
        "declassify=p",
    ];
    let out = wyrd(dir, &args);
    assert_eq!(out.status.code(), Some(0), "{name}: {}", stdout(&out));
    let mut carried = BTreeSet::new();
    labels_in(&json_of(&out)["value"], &mut carried);
    let written = |labels: BTreeSet<String>| labels.into_iter().collect::<Vec<_>>().join(",");
    (written(seen), written(carried))
}

#[test]
fn the_checker_sees_what_a_run_carries_form_by_form() {
    let dir = sandbox("bounds-flows");
    // Where the two agree: every way of computing, moving, and changing in place.
    let mut agreed = 0;
    for form in COMPUTED.iter().chain(MOVED).chain(CHANGED) {
        let (seen, carried) = seen_and_carried(&dir, form);
        assert_eq!(
            seen, carried,
            "`{}`: the checker and the run differ",
            form.0
        );
        assert_eq!(
            (seen.as_str(), carried.as_str()),
            (form.3, form.4),
            "`{}`",
            form.0
        );
        agreed += 1;
    }
    assert_eq!(agreed, 62);
}

#[test]
fn where_the_checker_and_a_run_differ_is_known_and_is_these() {
    let dir = sandbox("bounds-differ");
    // It says more where it cannot tell items, order, an early stop, or the sides of a
    // `Result` apart: advice that may be unneeded, never a label missed.
    for form in SAYS_MORE {
        let (seen, carried) = seen_and_carried(&dir, form);
        assert_eq!(
            (seen.as_str(), carried.as_str()),
            (form.3, form.4),
            "`{}`",
            form.0
        );
        assert!(carried.is_empty() && !seen.is_empty(), "`{}`", form.0);
    }
    // It says nothing where no signature says anything: the run still holds the label,
    // and it is the run that holds the sink.
    for form in NOT_SEEN {
        let (seen, carried) = seen_and_carried(&dir, form);
        assert_eq!(
            (seen.as_str(), carried.as_str()),
            (form.3, form.4),
            "`{}`",
            form.0
        );
    }
}

#[test]
fn an_audit_lists_what_is_declared_of_labels_and_where_they_can_go() {
    let dir = sandbox("bounds-audit");
    let out = wyrd(
        &dir,
        &with(&["--json", "audit", "examples/bounds.wy"], &GRANTED),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let audit = json_of(&out);
    assert_eq!(audit["schema"], "wyrd.audit.v0");
    assert_eq!(audit["status"], "audited");
    let again: Value = serde_json::from_str(&audit.to_string()).unwrap();
    assert_eq!(again, audit);
    let labels = &audit["labels"];
    assert_eq!(
        labels["fields"],
        json!([{ "record": "Site", "field": "name", "labels": ["internal"], "line": 24, "column": 24 }])
    );
    assert_eq!(
        labels["bounds"],
        json!([
            { "definition": "roster", "parameter": null, "labels": ["internal"], "line": 37, "column": 39 },
            { "definition": "publish", "parameter": "text", "labels": [], "line": 47, "column": 43 },
        ])
    );
    assert_eq!(
        labels["declassifications"],
        json!([{ "definition": "main", "to": [], "line": 62, "column": 17 }])
    );
    // The one write, and the labels the checker sees arrive: none, given the bound.
    assert_eq!(
        labels["sinks"],
        json!([{
            "definition": "publish", "capability": "Fs", "operation": "write",
            "labels": [], "line": 50, "column": 5,
        }])
    );
    assert_eq!(labels["advisories"].as_array().unwrap().len(), 1);
    assert_eq!(labels["advisories"][0]["code"], "W8004");
    // Under the flags: where a sink can send, and how the label stands there.
    assert_eq!(labels["flags"], json!({ "label": [], "clear": [] }));
    assert_eq!(labels["places"], json!(["fs:out"]));
    assert_eq!(
        labels["by_label"],
        json!([{
            "label": "internal",
            "fields": ["Site.name"],
            "bounds": [{ "definition": "roster", "parameter": null }],
            "sources": [],
            "clears": [],
            "declassify_granted": true,
            "arrives": [],
            "places": [{
                "place": "fs:out", "cleared": "no", "by": [],
                "flag": "--clear internal=fs:out",
            }],
        }])
    );
    assert!(labels["rests_on"]
        .as_str()
        .unwrap()
        .starts_with("declared labels"));
}

#[test]
fn an_audit_judges_each_label_at_each_place_by_the_flags_given() {
    let dir = sandbox("bounds-audit-flags");
    // The repair applied: the write is now seen to carry the label.
    let advice =
        json_of(&wyrd(&dir, &["--json", "check", "examples/bounds.wy"]))["advisories"][0].clone();
    fs::write(
        dir.join("examples/bounds.wy"),
        repaired(EXAMPLE, &advice["repair"]),
    )
    .unwrap();
    let flags = [
        "--label",
        "places=fs:examples/data",
        "--clear",
        "places=fs:out",
        "--clear",
        "internal=fs:out/site-names.txt",
        "--clear",
        "stray=fs:../elsewhere",
    ];
    let args = with(
        &with(&["--json", "audit", "examples/bounds.wy"], &GRANTED),
        &flags,
    );
    let audit = json_of(&wyrd(&dir, &args));
    let labels = &audit["labels"];
    assert_eq!(labels["advisories"], json!([]));
    assert_eq!(labels["sinks"][0]["labels"], json!(["internal"]));
    let by_label = labels["by_label"].as_array().unwrap();
    let of = |label: &str| {
        by_label
            .iter()
            .find(|entry| entry["label"] == label)
            .unwrap_or_else(|| panic!("no `{label}`: {labels}"))
    };
    // Declared, seen at the write, and cleared for one file of the directory granted.
    let internal = of("internal");
    assert_eq!(
        internal["arrives"],
        json!([{ "definition": "publish", "capability": "Fs", "operation": "write", "line": 50, "column": 5 }])
    );
    assert_eq!(internal["places"][0]["cleared"], "in-part");
    assert_eq!(
        internal["places"][0]["by"],
        json!(["--clear internal=fs:out/site-names.txt"])
    );
    // On a source: the checker cannot follow it, so there is no list of where it is
    // seen, which is not an empty one.
    let places = of("places");
    assert_eq!(places["sources"], json!(["places=fs:examples/data"]));
    assert_eq!(places["arrives"], Value::Null);
    assert_eq!(places["places"][0]["cleared"], "yes");
    assert_eq!(places["places"][0]["flag"], Value::Null);
    // A path only a run can resolve is not guessed at.
    assert_eq!(of("stray")["places"][0]["cleared"], "unresolved");

    let text = stdout(&wyrd(
        &dir,
        &with(&with(&["audit", "examples/bounds.wy"], &GRANTED), &flags),
    ));
    for line in [
        "labels (§11.3): what is declared, and where the checker sees it go",
        "  field      Site.name @ {internal}",
        "  bound      roster's result @ {internal}",
        "  bound      publish's parameter `text` @ {internal}",
        "  declassify main 62:17, keeping {}",
        "  sink       publish 50:5 Fs.write: `{internal}` seen arriving",
        "    sends to   fs:out",
        "               seen arriving at Fs.write in publish",
        "               may be taken off (`--grant declassify=internal`)",
        "               fs:out: cleared in part (`--clear internal=fs:out/site-names.txt`); elsewhere there a run refuses it (W8001)",
        "               fs:out: cleared (`--clear places=fs:out`)",
        "  this rests on declared labels, and on places as written: a run holds every sink, at the real path",
    ] {
        assert!(text.contains(&format!("\n{line}\n")), "missing `{line}` in:\n{text}");
    }
}

#[test]
fn an_audit_of_a_module_that_says_nothing_of_labels_is_what_it_was() {
    let dir = sandbox("bounds-audit-none");
    fs::write(
        dir.join("plain.wy"),
        "module plain\n\nfn main(fs: Fs) -> Str uses { io.fs.write } {\n    \
         fs.write(\"out/x.txt\", \"x\")?\n    \"done\"\n}\n",
    )
    .unwrap();
    let audit = json_of(&wyrd(
        &dir,
        &["--json", "audit", "plain.wy", "--grant", "fs.write=out"],
    ));
    assert!(audit.get("labels").is_none(), "{audit}");
    let text = stdout(&wyrd(
        &dir,
        &["audit", "plain.wy", "--grant", "fs.write=out"],
    ));
    assert!(!text.contains("labels (§11.3)"), "{text}");
    // A flag that names a label is something to say, of any module: the label is on
    // what a source answers, so it is taken to reach the write.
    let flagged = [
        "--json",
        "audit",
        "plain.wy",
        "--grant",
        "fs.write=out",
        "--label",
        "people=fs:data",
    ];
    let audit = json_of(&wyrd(&dir, &flagged));
    let labels = &audit["labels"];
    assert_eq!(labels["sinks"][0]["operation"], "write");
    assert_eq!(labels["by_label"][0]["label"], "people");
    assert_eq!(labels["by_label"][0]["places"][0]["cleared"], "no");
    assert_eq!(
        labels["by_label"][0]["places"][0]["flag"],
        "--clear people=fs:out"
    );
    // With no grant, there is nowhere to send anything.
    let audit = json_of(&wyrd(
        &dir,
        &["--json", "audit", "plain.wy", "--label", "people=fs:data"],
    ));
    assert_eq!(audit["labels"]["places"], Value::Null);
}

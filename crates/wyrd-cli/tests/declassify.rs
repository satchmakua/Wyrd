//! Declassification (M32, ADR-0041), end to end: programs run by the built binary in a
//! directory of their own. Nothing here reaches past it.
//!
//! What it holds the toolchain to: `declassify` from `std.labels` takes off a value the
//! labels a `Declassify` covers and no others; the operator grants that capability, by
//! label, and nothing does by default; each declassification is in the run's journal
//! and its ledger with its reason, the labels it took off, and the principal that made
//! it, and `journal show` and `why` list it; a replay, a preview, and an execution hold
//! a run to the ones it recorded; and a flow refused at a sink names a second repair
//! where the code there holds a `Declassify` that covers it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).expect("create the sandbox");
    fs::create_dir_all(dir.join("out")).expect("create its output directory");
    fs::write(dir.join("data/sites.txt"), "PDX,Portland\nSEA,Seattle\n").expect("its data");
    fs::write(dir.join("release.wy"), RELEASE).expect("its program");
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

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|why| panic!("{why}: {}", stdout(out)))
}

/// Whether `dir` holds nothing.
fn empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

/// Site names are internal. How many there are is computed from them, so it is internal
/// too, until it is declassified: then it is written where nothing was cleared for it.
/// The names themselves are sent as they are.
const RELEASE: &str = r#"module release

use std.labels.{declassify}

struct Site { id: Str, name: Str @ {internal} }

fn load(text: Str) -> List[Site] {
    var sites = []
    for line in text.lines() {
        let parts = line.split(",")
        sites.push(Site { id: parts.get(0).unwrap(), name: parts.get(1).unwrap() })
    }
    sites
}

fn main(fs: Fs, governance: Declassify) -> Str uses { declassify, io.fs.read, io.fs.write } {
    var names = ""
    for site in load(fs.read("data/sites.txt")?) {
        names = names ++ site.name ++ "\n"
    }
    let total = names.lines().len().to_str() ++ " sites"
    let count = declassify(total, to: {}, using: governance, reason: "a count, with no name in it")
    fs.write("out/count.txt", count)?
    fs.write("out/names.txt", names)?
    count
}
"#;

/// A record with two labels, and a declassification that takes off one of them.
const PEOPLE: &str = r#"module people

use std.labels.{declassify}

struct Person { id: Str, email: Str @ {pii}, team: Str @ {internal} }

fn main(fs: Fs, d: Declassify) -> Str uses { declassify, io.fs.write } {
    let ada = Person { id: "a1", email: "ada@example.com", team: "compilers" }
    let line = declassify(ada.email ++ " in " ++ ada.team, to: {internal}, using: d, reason: "a contact line")
    fs.write("out/line.txt", line)?
    line
}
"#;

const GRANTED: [&str; 4] = ["--grant", "fs=.", "--grant", "declassify=internal"];

/// `args`, then the grants every run of `RELEASE` here is given, then `more`.
fn granted<'a>(args: &[&'a str], more: &[&'a str]) -> Vec<&'a str> {
    let mut all = args.to_vec();
    all.extend(GRANTED);
    all.extend(more);
    all
}

/// A sandbox in which `RELEASE` has run to its end, recorded to `run.wyj` as
/// `human:satchel`, with the ledger every run writes beside it.
fn recorded(name: &str) -> PathBuf {
    let dir = sandbox(name);
    let more = [
        "--clear",
        "internal=fs:out",
        "--as",
        "human:satchel",
        "--record",
        "run.wyj",
    ];
    let out = wyrd(&dir, &granted(&["run", "release.wy"], &more));
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    dir
}

#[test]
fn a_count_is_declassified_and_the_names_are_refused_with_two_repairs() {
    let dir = sandbox("declassify-repairs");
    let out = wyrd(&dir, &granted(&["run", "release.wy"], &["--no-ledger"]));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains(
            "runtime error[W8001]: `Fs.write` would send data labeled `internal` to \
             `fs:out/names.txt`, and no clearance lets it go there"
        ),
        "{text}"
    );
    // The operator's repair, as before, and the program's own, which is new.
    assert!(
        text.contains(
            "  repair: if this data may go there, clear it: `--clear internal=fs:out/names.txt`"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "  or: declassify it there, by the `Declassify` this code holds, and state why: \
             `declassify(names, to: {}, using: governance, reason: ???)`"
        ),
        "{text}"
    );
    assert!(
        text.contains("declassified: 1 value, taking off {internal}"),
        "{text}"
    );
    // What was declassified went where nothing was cleared, and the names did not.
    assert_eq!(
        fs::read_to_string(dir.join("out/count.txt")).unwrap(),
        "2 sites"
    );
    assert!(!dir.join("out/names.txt").exists());

    // The same as data.
    let json_run = granted(&["--json", "run", "release.wy"], &["--no-ledger"]);
    let report = json_of(&wyrd(&dir, &json_run));
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["code"], "W8001", "{report}");
    assert_eq!(report["flow"]["labels"], json!(["internal"]));
    assert_eq!(
        report["repair"]["flag"],
        "--clear internal=fs:out/names.txt"
    );
    assert_eq!(
        report["declassified"],
        json!({ "count": 1, "removed": ["internal"] })
    );
    assert_eq!(
        report["declassify"]["replacement"],
        "declassify(names, to: {}, using: governance, reason: ???)"
    );

    // The first repair lets the names go as they are, labeled.
    let cleared = ["--clear", "internal=fs:out/names.txt", "--no-ledger"];
    let out = wyrd(&dir, &granted(&["run", "release.wy"], &cleared));
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(dir.join("out/names.txt").exists());
}

#[test]
fn the_second_repair_declassifies_at_the_sink_and_its_reason_is_a_hole() {
    let dir = sandbox("declassify-second-repair");
    let json_run =
        |file: &'static str| wyrd(&dir, &granted(&["--json", "run", file], &["--no-ledger"]));
    let report = json_of(&json_run("release.wy"));
    let edit = &report["declassify"];
    let (start, end) = (
        usize::try_from(edit["span"]["start"].as_u64().unwrap()).unwrap(),
        usize::try_from(edit["span"]["end"].as_u64().unwrap()).unwrap(),
    );
    assert_eq!(&RELEASE[start..end], "names");

    // Applied, the program checks, and the run stops at the hole: nothing is sent.
    let mut repaired = RELEASE.to_string();
    repaired.replace_range(start..end, edit["replacement"].as_str().unwrap());
    fs::write(dir.join("repaired.wy"), &repaired).unwrap();
    fs::remove_file(dir.join("out/count.txt")).unwrap();
    let out = json_run("repaired.wy");
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert_eq!(json_of(&out)["code"], "W3011", "{}", stdout(&out));
    assert!(!dir.join("out/names.txt").exists());

    // With the reason written, both are sent, and the run says what it took off.
    let stated = repaired.replace("reason: ???", "reason: \"site names are public\"");
    fs::write(dir.join("stated.wy"), stated).unwrap();
    let out = json_run("stated.wy");
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["declassified"]["count"], 2);
    assert!(report["value"].get("labels").is_none(), "{report}");
    assert_eq!(
        fs::read_to_string(dir.join("out/names.txt")).unwrap(),
        "Portland\nSeattle\n"
    );

    // A source the operator labels: the count now carries that label too, and the grant
    // does not cover it, so the declassification itself is refused, with the flag.
    let labeled = ["--label", "places=fs:data", "--no-ledger"];
    let out = wyrd(&dir, &granted(&["--json", "run", "release.wy"], &labeled));
    let report = json_of(&out);
    assert_eq!(report["code"], "W2110", "{report}");
    assert_eq!(report["repair"]["flag"], "--grant declassify=places");
    assert!(report.get("declassify").is_none(), "{report}");
}

#[test]
fn it_is_journaled_with_its_reason_its_labels_and_who_made_it() {
    let dir = recorded("declassify-journal");
    // The journal is intact, and replays to the same run, declassification and all.
    let verified = wyrd(&dir, &["journal", "verify", "run.wyj"]);
    assert!(verified.status.success(), "{}", stdout(&verified));
    let replay = wyrd(&dir, &["replay", "run.wyj"]);
    assert!(replay.status.success(), "{}", stdout(&replay));
    assert!(stdout(&replay).contains("the same"), "{}", stdout(&replay));

    let shown = stdout(&wyrd(&dir, &["journal", "show", "run.wyj"]));
    assert!(
        shown.contains("granted  fs=., declassify=internal"),
        "{shown}"
    );
    assert!(
        shown.contains("Declassify.declassify under #1 `Declassify` granted for internal"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "taking off {internal}, leaving no label, because \"a count, with no name in it\" \
             → done"
        ),
        "{shown}"
    );

    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"]));
    let events = shown["events"].as_array().unwrap();
    let made: Vec<&Value> = events.iter().filter(|e| e["op"] == "declassify").collect();
    let [event] = made.as_slice() else {
        panic!("one declassification: {shown}");
    };
    assert_eq!(event["args"]["removed"], json!(["internal"]));
    assert_eq!(event["args"]["to"], json!([]));
    assert_eq!(event["args"]["reason"], "a count, with no name in it");
    assert!(
        event["args"]["value"]["bytes"].as_u64().unwrap() > 0,
        "{event}"
    );
    assert_eq!(event["result"], json!({ "ok": null }));
    assert_eq!(event["provenance"]["operation"], "Declassify.declassify");
    assert_eq!(event["provenance"]["principal"], "human:satchel");
    assert_eq!(
        event["provenance"]["authority"],
        json!(["#1 `Declassify` granted for internal"])
    );
    assert!(event.get("previewed").is_none(), "{event}");
    // It comes before the write of what it released. What was declassified is in the
    // journal sealed, under the key the run kept apart from it (M35): the value with
    // the label it carried is nowhere in the clear, and the record that holds it is
    // the one the event names.
    let write = events.iter().find(|e| e["op"] == "fs.write").unwrap();
    assert!(event["index"].as_u64().unwrap() < write["index"].as_u64().unwrap());
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    assert!(
        !journal.contains(r#"\"labels\":[\"internal\"]"#),
        "{journal}"
    );
    let name = event["args"]["value"]["sealed"].as_str().unwrap();
    assert!(name.starts_with("keyed:"), "{event}");
    assert!(
        journal.contains(&format!(r#""kind":"sealed","hash":"{name}""#)),
        "{journal}"
    );
    assert_eq!(shown["key"], json!(key_of(&journal)), "{shown}");
}

/// The id of the key a journal or a ledger names, from its `key` record.
fn key_of(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.contains(r#""kind":"key""#))
        .expect("the file names a key");
    let record: Value = serde_json::from_str(line.split_once(' ').unwrap().1).unwrap();
    record["id"].as_str().unwrap().to_string()
}

#[test]
fn the_ledger_holds_it_and_why_lists_it() {
    let dir = recorded("declassify-ledger");
    // The ledger, written beside the run: the same event, the value by a keyed hash
    // (M35: the hash of a value this short is not found by trying), the reason in the
    // clear, and no payload at all.
    let ledger = fs::read_to_string(dir.join(".wyrd/ledger/run-1.wyl")).unwrap();
    assert!(!ledger.contains(r#""kind":"blob""#), "{ledger}");
    assert!(!ledger.contains(r#""kind":"sealed""#), "{ledger}");
    assert!(!ledger.contains("2 sites"), "{ledger}");
    let line = ledger
        .lines()
        .find(|line| line.contains(r#""op":"declassify""#))
        .expect("the declassification is in the ledger");
    let record: Value = serde_json::from_str(line.split_once(' ').unwrap().1).unwrap();
    assert_eq!(record["args"]["reason"], "a count, with no name in it");
    assert_eq!(record["args"]["removed"], json!(["internal"]));
    assert_eq!(record["provenance"]["principal"], "human:satchel");
    let name = record["args"]["value"].as_str().unwrap();
    let digits = name.strip_prefix("keyed:").expect("a keyed hash");
    assert!(
        digits.len() == 64 && digits.chars().all(|c| c.is_ascii_hexdigit()),
        "{name}"
    );
    // The journal and the ledger of one run are under one key, so the value has one
    // name in both.
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    assert_eq!(key_of(&ledger), key_of(&journal));
    assert!(journal.contains(name), "{journal}");
    let verified = wyrd(&dir, &["journal", "verify", ".wyrd/ledger/run-1.wyl"]);
    assert!(verified.status.success(), "{}", stdout(&verified));

    // `why`, of the file it released: from the journal, and from the ledgers.
    let why = stdout(&wyrd(
        &dir,
        &["why", "run.wyj", "--output", "out/count.txt"],
    ));
    assert!(why.contains("what it declassified before it"), "{why}");
    assert!(
        why.contains("because \"a count, with no name in it\""),
        "{why}"
    );
    assert!(
        why.contains(
            "for Declassify.declassify under #1 `Declassify` granted for internal as \
             human:satchel"
        ),
        "{why}"
    );
    let asked = ["--json", "why", "run.wyj", "--output", "out/names.txt"];
    let why = json_of(&wyrd(&dir, &asked));
    assert_eq!(why["schema"], "wyrd.why.v0");
    let listed = why["declassifications"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{why}");
    assert_eq!(listed[0]["op"], "declassify");
    assert_eq!(listed[0]["args"]["reason"], "a count, with no name in it");
    assert_eq!(listed[0]["provenance"]["principal"], "human:satchel");
    // Nothing is said of what came before any declassification.
    let before = json_of(&wyrd(&dir, &["--json", "why", "run.wyj", "--event", "0"]));
    assert!(before.get("declassifications").is_none(), "{before}");
    let from_ledgers = stdout(&wyrd(&dir, &["why", "--output", "out/count.txt"]));
    assert!(
        from_ledgers.contains("what it declassified before it"),
        "{from_ledgers}"
    );
    assert!(
        from_ledgers.contains("taking off {internal}, leaving no label"),
        "{from_ledgers}"
    );
}

#[test]
fn a_preview_makes_it_and_an_execution_is_held_to_it() {
    let dir = sandbox("declassify-preview");
    let clear = ["--clear", "internal=fs:out"];
    let preview = wyrd(
        &dir,
        &granted(
            &["run", "release.wy"],
            &[clear[0], clear[1], "--preview", "p.wyj", "--no-ledger"],
        ),
    );
    assert!(preview.status.success(), "{}", stdout(&preview));
    assert!(empty(&dir.join("out")), "a preview writes nothing");
    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "p.wyj"]));
    let events = shown["events"].as_array().unwrap();
    // The declassification was made, by the previewed run; the writes were not.
    let made = events.iter().find(|e| e["op"] == "declassify").unwrap();
    assert!(made.get("previewed").is_none(), "{made}");
    let writes: Vec<&Value> = events.iter().filter(|e| e["op"] == "fs.write").collect();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|e| e["previewed"] == true), "{shown}");

    // Executed, the acts are made, and the execution's own record holds the
    // declassification beside them.
    let executed = wyrd(
        &dir,
        &[
            "run",
            "--execute",
            "p.wyj",
            "--record",
            "done.wyj",
            "--no-ledger",
        ],
    );
    assert!(executed.status.success(), "{}", stdout(&executed));
    assert_eq!(
        fs::read_to_string(dir.join("out/count.txt")).unwrap(),
        "2 sites"
    );
    let done = json_of(&wyrd(&dir, &["--json", "journal", "show", "done.wyj"]));
    let ops: Vec<&str> = done["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["op"].as_str().unwrap())
        .collect();
    assert!(ops.contains(&"declassify"), "{ops:?}");
    assert_eq!(ops.iter().filter(|op| **op == "fs.write").count(), 2);

    // A durable run intends its acts, and a declassification is not one: the journal
    // verifies, with an intent for each write and none for the declassification.
    let durable = wyrd(
        &dir,
        &granted(
            &["run", "release.wy"],
            &[clear[0], clear[1], "--durable", "d.wyj", "--no-ledger"],
        ),
    );
    assert!(durable.status.success(), "{}", stdout(&durable));
    let verified = wyrd(&dir, &["journal", "verify", "d.wyj"]);
    assert!(verified.status.success(), "{}", stdout(&verified));
    let text = fs::read_to_string(dir.join("d.wyj")).unwrap();
    let intents: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(r#""kind":"intent""#))
        .collect();
    assert_eq!(intents.len(), 2, "{intents:?}");
    assert!(intents
        .iter()
        .all(|line| line.contains(r#""op":"fs.write""#)));
    assert!(text.contains(r#""op":"declassify""#));
}

#[test]
fn another_program_is_stopped_at_a_declassification_its_preview_did_not_record() {
    let dir = sandbox("declassify-execute-other");
    let previewed = [
        "--clear",
        "internal=fs:out",
        "--preview",
        "p.wyj",
        "--no-ledger",
    ];
    let preview = wyrd(&dir, &granted(&["run", "release.wy"], &previewed));
    assert!(preview.status.success(), "{}", stdout(&preview));

    // The same program with another reason, held to the preview: it stops where the
    // declassification differs, before any act.
    let edited = RELEASE.replace("a count, with no name in it", "another reason");
    fs::write(dir.join("edited.wy"), edited).unwrap();
    let executed = ["run", "edited.wy", "--execute", "p.wyj", "--no-ledger"];
    let out = wyrd(&dir, &executed);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains("before anything the preview did not record"),
        "{text}"
    );
    assert!(
        text.contains("the preview recorded: declassify")
            && text.contains("because \"a count, with no name in it\""),
        "{text}"
    );
    assert!(
        text.contains("this run asked for:   declassify")
            && text.contains("because \"another reason\""),
        "{text}"
    );
    assert!(text.contains("0 of 2 previewed acts performed"), "{text}");
    assert!(empty(&dir.join("out")));
}

#[test]
fn nothing_is_granted_by_default_and_a_label_not_covered_stays_on() {
    let dir = sandbox("declassify-grants");
    fs::write(dir.join("people.wy"), PEOPLE).unwrap();

    // Nothing is granted by default: the run does not start.
    let ungranted = ["run", "release.wy", "--grant", "fs=.", "--no-ledger"];
    let out = wyrd(&dir, &ungranted);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains(
            "error[W2108]: `main` takes `governance: Declassify`, and this run was not granted \
             `Declassify`"
        ),
        "{text}"
    );
    assert!(text.contains("`--grant declassify=<label>`"), "{text}");
    assert!(empty(&dir.join("out")));

    // A label the grant does not cover stays on, and the refusal names the flag.
    let run = |grant: &'static str| {
        let args = [
            "--json",
            "run",
            "people.wy",
            "--grant",
            "fs=.",
            "--no-ledger",
            "--grant",
            grant,
        ];
        wyrd(&dir, &args)
    };
    let out = run("declassify=internal");
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["code"], "W2110", "{report}");
    assert_eq!(
        report["error"],
        "capability denied: this run's grant of `Declassify` does not authorize taking `pii` \
         off a value (granted: internal)"
    );
    assert_eq!(report["repair"]["flag"], "--grant declassify=pii");
    assert_eq!(report["limit"]["capability"], "Declassify");
    assert_eq!(report["limit"]["limit"], "label");
    assert_eq!(report["limit"]["set_by"], "operator");
    assert_eq!(report["limit"]["asked"], "pii");
    assert!(empty(&dir.join("out")));

    // Granted, the label comes off, and the one the program keeps stays on: the write
    // is then held for `internal`, which nothing clears. The capability here does not
    // cover `internal`, so the refusal names the flag and no second repair.
    let report = json_of(&run("declassify=pii"));
    assert_eq!(report["code"], "W8001", "{report}");
    assert_eq!(report["flow"]["labels"], json!(["internal"]));
    assert_eq!(report["declassified"]["removed"], json!(["pii"]));
    assert!(report.get("declassify").is_none(), "{report}");
}

#[test]
fn a_flag_that_does_not_read_and_a_run_that_carries_no_labels_are_refused() {
    let dir = sandbox("declassify-refused");
    fs::write(dir.join("people.wy"), PEOPLE).unwrap();
    for (flag, says) in [
        ("declassify=internal,pii", "one label to a flag"),
        ("declassify=not a label", "does not name a label"),
    ] {
        let args = [
            "run",
            "people.wy",
            "--grant",
            "fs=.",
            "--grant",
            flag,
            "--no-ledger",
        ];
        let out = wyrd(&dir, &args);
        assert!(!out.status.success(), "{flag}");
        assert!(stderr(&out).contains(says), "{flag}: {}", stderr(&out));
    }

    // Compiled code carries no labels, and a run that may declassify carries them.
    fs::write(
        dir.join("plain.wy"),
        "module plain\n\nfn main() -> Int { 1 + 2 }\n",
    )
    .unwrap();
    let compiled = [
        "--json",
        "run",
        "plain.wy",
        "--grant",
        "declassify=internal",
        "--compiled",
        "--no-ledger",
    ];
    let out = wyrd(&dir, &compiled);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let refusal = &json_of(&out)["refusals"][0];
    assert_eq!(refusal["code"], "W4001");
    assert!(
        refusal["message"]
            .as_str()
            .unwrap()
            .contains("is granted a `Declassify`"),
        "{refusal}"
    );

    // A run inside the component is given no labels yet, and so no `Declassify`.
    let inside = [
        "run",
        "plain.wy",
        "--grant",
        "declassify=internal",
        "--component",
        "weft.wasm",
    ];
    let out = wyrd(&dir, &inside);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("cannot be given with `--component`"),
        "{}",
        stderr(&out)
    );

    // A session brokers a process's calls, whose data carries no labels.
    let out = wyrd(&dir, &["session", "--grant", "declassify=internal"]);
    assert!(!out.status.success());
    let said = format!("{}{}", stdout(&out), stderr(&out));
    assert!(said.contains("nothing to declassify"), "{said}");
}

#[test]
fn the_checker_reads_it_as_the_operation_it_stands_for() {
    let dir = sandbox("declassify-check");
    let effects = json_of(&wyrd(&dir, &["--json", "effects", "release.wy"]));
    let main = effects["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "main")
        .expect("main");
    assert_eq!(
        main["effects"],
        json!(["declassify", "io.fs.read", "io.fs.write"]),
        "{effects}"
    );

    let elaborated = json_of(&wyrd(&dir, &["--json", "elaborate", "release.wy"]));
    assert_eq!(elaborated["schema"], "wyrd.elaborate.v0");
    assert_eq!(elaborated["changed"], true);
    assert!(
        elaborated["elaborated"]
            .as_str()
            .unwrap()
            .contains("governance.declassify(total, {}, \"a count, with no name in it\")"),
        "{elaborated}"
    );

    // A call that leaves the reason out is refused where it is written, and the repair
    // puts a hole there: the reason is the author's to give.
    let unstated = RELEASE.replace(", reason: \"a count, with no name in it\"", "");
    fs::write(dir.join("unstated.wy"), &unstated).unwrap();
    let out = wyrd(&dir, &["--json", "check", "unstated.wy"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["code"], "W8002");
    assert_eq!(diagnostics[0]["repair"]["replacement"], ", reason: ???");
    // And it does not run.
    let out = wyrd(&dir, &granted(&["run", "unstated.wy"], &["--no-ledger"]));
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("W8002"), "{}", stdout(&out));
    assert!(empty(&dir.join("out")));

    // Without the import the name means nothing, and the repair is the import.
    let bare = RELEASE.replace("use std.labels.{declassify}\n\n", "");
    fs::write(dir.join("bare.wy"), bare).unwrap();
    let report = json_of(&wyrd(&dir, &["--json", "check", "bare.wy"]));
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics[0]["code"], "W0207", "{report}");
    assert_eq!(
        diagnostics[0]["repair"]["description"],
        "import it: `use std.labels.{declassify}`"
    );

    // The audit says what supplies the capability, before anything runs.
    let audit = stdout(&wyrd(&dir, &["audit", "release.wy"]));
    assert!(
        audit.contains("governance: Declassify, supplied by `--grant declassify=<label>`"),
        "{audit}"
    );
}

#[test]
fn a_policy_can_say_who_declassifies_and_which_labels_may_be_granted() {
    let dir = sandbox("declassify-policy");
    fs::write(
        dir.join("rules.wyp"),
        "policy PeopleRelease {\n    deny effect declassify when principal.kind == \"model\"\n}\n\n\
         policy InternalOnly {\n    require declassify.labels within [\"internal\"]\n}\n",
    )
    .unwrap();
    let run = |more: &[&str]| {
        let held = [
            "--clear",
            "internal=fs:out",
            "--policy",
            "rules.wyp",
            "--no-ledger",
        ];
        let mut args = granted(&["--json", "run", "release.wy"], &held);
        args.extend(more);
        wyrd(&dir, &args)
    };
    // A person, granted the one label the policy allows: it runs.
    let out = run(&["--as", "human:satchel"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(json_of(&out)["declassified"]["count"], 1);

    // A model may not declassify: refused before it starts, by the entry point's row.
    fs::remove_dir_all(dir.join("out")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    let out = run(&["--as", "human:satchel/model:claude@2026-11-19"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(text.contains("PeopleRelease"), "{text}");
    assert!(text.contains("declassify"), "{text}");
    assert!(empty(&dir.join("out")));

    // A grant of a label the policy does not allow is refused, and the repair is to run
    // without it.
    let out = run(&["--as", "human:satchel", "--grant", "declassify=pii"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    let refusal = &report["refusals"][0];
    assert_eq!(refusal["code"], "W7003", "{report}");
    assert_eq!(refusal["policy"], "InternalOnly", "{report}");
    assert!(
        refusal["repair"]["description"]
            .as_str()
            .unwrap()
            .contains("run without `--grant declassify=pii`"),
        "{report}"
    );
}

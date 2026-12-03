//! Sealed records (M35, §13.4, ADR-0044), end to end: programs run by the built binary in
//! a directory of their own, with the key directory inside it. Nothing here reaches past
//! that directory, and no key leaves it: a test that holds a key file's text never prints
//! it.
//!
//! What it holds the toolchain to: a run that records a payload carrying a label seals it
//! in its journal and names it by a keyed hash in its ledger, under a key of its own, kept
//! in a file apart from both; a run that records nothing labeled makes no key; `journal
//! verify`, `journal show`, `replay`, and `why` read a sealed record with its key and say
//! what they could not read without it; a run that cannot keep a key stops before
//! anything labeled is recorded or sent; `journal shred` destroys the key and appends a
//! tombstone, after which the record's chain still verifies and a replay stops at the
//! first payload it cannot read; and a preview and a durable run go on only with their
//! keys.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

/// Read a private file, write its text in capitals where it is cleared to go, print a
/// word, and give back how many lines it had. Everything but the word carries `private`
/// when the directory it reads is labeled.
const NOTES: &str = r#"module notes

fn main(fs: Fs) -> Str uses { io.fs.read, io.fs.write, io.print } {
    let text = fs.read("data/notes.txt")?
    fs.write("out/copy.txt", text.upper())?
    io.print("copied")
    text.lines().len().to_str()
}
"#;

/// What the private file holds.
const PRIVATE: &str = "the vault code is plugh\nsecond line\n";

/// Pieces of what the private file holds, and of what the program makes of it: none may
/// be in a record in the clear. Each has a letter no hash is written with, so that none
/// is found in a record by chance.
const SECRETS: [&str; 6] = [
    "plugh",
    "PLUGH",
    "vault",
    "VAULT",
    "second line",
    "SECOND LINE",
];

const GRANTS: [&str; 4] = ["--grant", "fs.read=data", "--grant", "fs.write=out"];

/// What labels the file read, and clears what is computed from it to be written.
const LABELS: [&str; 4] = ["--label", "private=fs:data", "--clear", "private=fs:out"];

/// Who destroys a key in these tests, and under what authority.
const SAID: [&str; 4] = [
    "--as",
    "human:satchel",
    "--authority",
    "retention policy 7, request 41",
];

/// The ledger of the first run made in a sandbox.
const LEDGER: &str = ".wyrd/ledger/run-1.wyl";

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).expect("create the sandbox");
    fs::create_dir_all(dir.join("out")).expect("create its output directory");
    fs::create_dir_all(dir.join("empty")).expect("create a key directory with no key in it");
    fs::write(dir.join("data/notes.txt"), PRIVATE).expect("its data");
    fs::write(dir.join("notes.wy"), NOTES).expect("its program");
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

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// `args`, then the grants and the labels a sealed run here is given, then `more`.
fn labeled<'a>(args: &[&'a str], more: &[&'a str]) -> Vec<&'a str> {
    let mut all = args.to_vec();
    all.extend(GRANTS);
    all.extend(LABELS);
    all.extend(more);
    all
}

/// `args`, then `more`.
fn with<'a>(args: &[&'a str], more: &[&'a str]) -> Vec<&'a str> {
    let mut all = args.to_vec();
    all.extend(more);
    all
}

/// A sandbox in which `NOTES` has run to its end under the labels, recorded to `run.wyj`
/// with its ledger beside it, and the id of the key the run made.
fn recorded(name: &str) -> (PathBuf, String) {
    let dir = sandbox(name);
    let id = record(&dir, "run.wyj");
    (dir, id)
}

/// Run `NOTES` under the labels in `dir`, recorded to `journal`. Gives the id of the key
/// the run made.
fn record(dir: &Path, journal: &str) -> String {
    let args = labeled(&["--json", "run", "notes.wy"], &["--record", journal]);
    let out = wyrd(dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    let id = report["sealed"]["key"]
        .as_str()
        .expect("the run made a key");
    id.to_string()
}

/// The same, and then the key destroyed through the journal. Gives the report of that.
fn shredded(name: &str) -> (PathBuf, String, Value) {
    let (dir, id) = recorded(name);
    let out = wyrd(
        &dir,
        &with(&["--json", "journal", "shred", "run.wyj"], &SAID),
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    (dir, id, report)
}

/// Where a sandbox keeps the key `id`, as a report writes it.
fn key_path(id: &str) -> String {
    format!(".wyrd/keys/{id}.key")
}

/// The records of a journal or a ledger, as JSON.
fn records(text: &str) -> Vec<Value> {
    text.lines()
        .skip(1)
        .map(|line| {
            let record = line.split_once(' ').expect("a link, then a record").1;
            serde_json::from_str(record).expect("a record is JSON")
        })
        .collect()
}

/// The records of one kind.
fn of_kind(text: &str, kind: &str) -> Vec<Value> {
    let mut all = records(text);
    all.retain(|record| record["kind"] == kind);
    all
}

/// Every keyed name a record's text holds.
fn keyed_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("keyed:") {
        names.insert(rest[at..].chars().take("keyed:".len() + 64).collect());
        rest = &rest[at + "keyed:".len()..];
    }
    names
}

/// Whether `id` is written as a key's id is: 32 lowercase hex digits.
fn is_key_id(id: &str) -> bool {
    id.len() == 32
        && id
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Hold a record to holding nothing of what was private.
fn holds_no_secret(name: &str, text: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "the {name} holds `{secret}`");
    }
}

#[test]
fn a_labeled_run_is_recorded_sealed_under_a_key_kept_apart_from_it() {
    let dir = sandbox("sealed-recorded");
    let args = labeled(&["--json", "run", "notes.wy"], &["--record", "run.wyj"]);
    let out = wyrd(&dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["value"]["labels"], json!(["private"]));
    let id = report["sealed"]["key"].as_str().unwrap();
    assert!(is_key_id(id), "{id}");
    assert_eq!(report["sealed"]["file"], json!(key_path(id)));

    // The key file: one line, its format's name and 64 hex digits, in a directory that
    // git ignores whole. Its text is held here and shown nowhere.
    let key = read(&dir.join(key_path(id)));
    let digits = key
        .strip_prefix("wyrd.key.v0 ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("a key file is its format's name, the key, and a newline");
    assert!(
        digits.len() == 64 && digits.chars().all(|c| c.is_ascii_hexdigit()),
        "the key is 64 hex digits"
    );
    assert_eq!(read(&dir.join(".wyrd/keys/.gitignore")), "*\n");

    // Neither record holds the key, or anything of what carried the label. Both name the
    // key by its id, and name each payload alike: one run, one key.
    let journal = read(&dir.join("run.wyj"));
    let ledger = read(&dir.join(LEDGER));
    for (name, text) in [("journal", &journal), ("ledger", &ledger)] {
        assert!(!text.contains(digits), "the {name} holds the key");
        holds_no_secret(name, text);
        let named = of_kind(text, "key");
        assert_eq!(named.len(), 1, "the {name} names one key");
        assert_eq!(named[0]["id"], id, "{name}");
    }
    let names = keyed_names(&journal);
    assert_eq!(names.len(), 4, "{names:?}");
    assert_eq!(keyed_names(&ledger), names);
    // The journal holds each sealed, and the ledger holds no payload at all.
    let sealed: BTreeSet<String> = of_kind(&journal, "sealed")
        .iter()
        .map(|record| record["hash"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(sealed, names);
    assert!(of_kind(&ledger, "sealed").is_empty());
    assert!(of_kind(&ledger, "blob").is_empty());
    // What the run wrote is what it was cleared to write: sealing is of the record.
    assert_eq!(read(&dir.join("out/copy.txt")), PRIVATE.to_uppercase());
}

#[test]
fn each_run_has_a_key_of_its_own_and_a_run_with_no_label_has_none() {
    let (dir, first) = recorded("sealed-per-run");
    let keys = |dir: &Path| -> usize {
        fs::read_dir(dir.join(".wyrd/keys"))
            .unwrap()
            .filter(|entry| {
                let path = entry.as_ref().unwrap().path();
                path.extension().is_some_and(|kind| kind == "key")
            })
            .count()
    };
    assert_eq!(keys(&dir), 1);

    // A second run of the same program on the same data: another key, so the same text
    // has another name, and nothing links the two records by what they hold.
    let args = labeled(&["run", "notes.wy"], &["--record", "again.wyj"]);
    let out = wyrd(&dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    let again = read(&dir.join("again.wyj"));
    let second = of_kind(&again, "key")[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(second, first);
    assert!(
        stdout(&out).contains(&format!(
            "sealed: what carried a label is recorded under the key {second}, kept in {}\n",
            key_path(&second)
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(keys(&dir), 2);
    let names = keyed_names(&read(&dir.join("run.wyj")));
    assert!(names.is_disjoint(&keyed_names(&again)));

    // The same program with nothing labeled: no key is made, the record names none, and
    // the report says nothing of one.
    let args = with(&["--json", "run", "notes.wy"], &GRANTS);
    let out = wyrd(&dir, &with(&args, &["--record", "plain.wyj"]));
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(json_of(&out).get("sealed").is_none(), "{}", stdout(&out));
    let plain = read(&dir.join("plain.wyj"));
    assert!(of_kind(&plain, "key").is_empty());
    assert!(of_kind(&plain, "sealed").is_empty());
    assert!(keyed_names(&plain).is_empty());
    assert!(
        plain.contains("plugh"),
        "an unlabeled read is recorded as read"
    );
    assert_eq!(keys(&dir), 2);
}

#[test]
fn verify_and_show_read_a_sealed_record_with_its_key() {
    let (dir, id) = recorded("sealed-verify");
    let verified = json_of(&wyrd(&dir, &["--json", "journal", "verify", "run.wyj"]));
    assert_eq!(verified["schema"], "wyrd.journal.verify.v0");
    assert_eq!(verified["ok"], true, "{verified}");
    assert_eq!(verified["key"], id);
    assert_eq!(verified["sealed"], 4);
    assert_eq!(verified["opened"], 4);
    for absent in [
        "tombstone",
        "unopened",
        "key_kept",
        "key_destroyed",
        "broken",
    ] {
        assert_eq!(verified[absent], Value::Null, "{absent}: {verified}");
    }
    assert_eq!(verified["shredded"], false);
    let text = stdout(&wyrd(&dir, &["journal", "verify", "run.wyj"]));
    assert!(
        text.contains(&format!(
            "sealed: 4 sealed payloads under the key `{id}`; each opens with the key in \
             `.wyrd/keys` and is what its name says\n"
        )),
        "{text}"
    );

    // Without the key the chain and every record's form are still checked: the record is
    // intact, and the report says what was not opened and the flag that would open it.
    let out = wyrd(
        &dir,
        &["--json", "journal", "verify", "run.wyj", "--keys", "empty"],
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let unopened = json_of(&out);
    assert_eq!(unopened["ok"], true);
    assert_eq!(unopened["sealed"], 4);
    assert_eq!(unopened["opened"], Value::Null);
    assert_eq!(unopened["head"], verified["head"]);
    let text = stdout(&wyrd(
        &dir,
        &["journal", "verify", "run.wyj", "--keys", "empty"],
    ));
    assert!(
        text.contains(
            "which is not in `empty`: not opened (`--keys <dir>` names the directory that \
             holds it)"
        ),
        "{text}"
    );

    // The ledger is checked the same way: it holds names, and nothing to open.
    let ledger = json_of(&wyrd(&dir, &["--json", "journal", "verify", LEDGER]));
    assert_eq!(ledger["ok"], true, "{ledger}");
    assert_eq!(ledger["key"], id);
    assert_eq!(ledger["sealed"], 4);
    assert_eq!(ledger["opened"], 0);

    // `show` gives a sealed payload's size and name, never its text, and the run's value
    // and output only with the key.
    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"]));
    assert_eq!(shown["schema"], "wyrd.journal.show.v0");
    assert_eq!(shown["key"], id);
    assert_eq!(shown["sealed"], 4);
    assert_eq!(shown["tombstone"], Value::Null);
    let answer = &shown["events"][5]["result"]["ok"];
    assert_eq!(answer["bytes"], PRIVATE.len());
    assert!(answer["sealed"].as_str().unwrap().starts_with("keyed:"));
    assert_eq!(
        shown["end"]["value"],
        json!({ "kind": "str", "labels": ["private"], "value": "2" })
    );
    assert_eq!(shown["end"]["output"], json!(["copied"]));
    let locked = json_of(&wyrd(
        &dir,
        &["--json", "journal", "show", "run.wyj", "--keys", "empty"],
    ));
    assert_eq!(locked["events"][5]["result"]["ok"], *answer);
    assert!(locked["end"]["value"]["sealed"]
        .as_str()
        .unwrap()
        .starts_with("keyed:"));
    assert_eq!(locked["end"]["output"], Value::Null);
    let text = stdout(&wyrd(
        &dir,
        &["journal", "show", "run.wyj", "--keys", "empty"],
    ));
    assert!(
        text.contains("ended ok, returning a value that is sealed\n  its output is sealed"),
        "{text}"
    );
    holds_no_secret("report", &text);
}

#[test]
fn a_replay_without_the_key_stops_at_the_first_sealed_payload() {
    let (dir, id) = recorded("sealed-replay");
    let out = wyrd(&dir, &["--json", "replay", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let replayed = json_of(&out);
    assert_eq!(replayed["schema"], "wyrd.replay.v0");
    assert_eq!(replayed["status"], "replayed");
    assert_eq!(replayed["sealed"], Value::Null);
    assert_eq!(
        replayed["interactions"],
        json!({ "recorded": 8, "answered": 8 })
    );

    // Without the key: the five interactions before the labeled read are replayed and
    // compared, and the replay stops there. It did not diverge, and it did not finish.
    let out = wyrd(&dir, &["--json", "replay", "run.wyj", "--keys", "empty"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let stopped = json_of(&out);
    assert_eq!(stopped["status"], "sealed", "{stopped}");
    assert_eq!(stopped["divergence"], Value::Null);
    assert_eq!(stopped["value"], Value::Null);
    assert_eq!(
        stopped["interactions"],
        json!({ "recorded": 8, "answered": 5 })
    );
    let sealed = &stopped["sealed"];
    assert_eq!(sealed["at"], "event 5");
    assert_eq!(sealed["key"], id);
    assert_eq!(sealed["shredded"], false);
    assert_eq!(
        sealed["repair"],
        json!({
            "description": "name the directory that holds the key",
            "flag": "--keys",
            "value": "<dir>",
        })
    );
    let text = stdout(&wyrd(&dir, &["replay", "run.wyj", "--keys", "empty"]));
    assert!(
        text.contains(&format!(
            "stopped at event 5 of run.wyj, which holds a sealed payload: it is sealed under \
             the key `{id}`, which is not in `empty`: `--keys <dir>` names the directory that \
             holds it\n  the 5 interactions before it are the recorded run's; nothing after \
             it was replayed\n"
        )),
        "{text}"
    );
    holds_no_secret("report", &text);

    // The repair, given, lets it go on to the end.
    let out = wyrd(&dir, &["replay", "run.wyj", "--keys", ".wyrd/keys"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(
        stdout(&out).contains(
            "replayed run.wyj: the same 8 interactions, output, and result as the recorded run"
        ),
        "{}",
        stdout(&out)
    );
}

#[test]
fn why_shows_a_sealed_result_and_holds_a_file_to_a_keyed_hash_only_with_the_key() {
    let (dir, _) = recorded("sealed-why");
    let asked = ["--json", "why", "run.wyj", "--result"];
    let why = json_of(&wyrd(&dir, &asked));
    assert_eq!(why["schema"], "wyrd.why.v0");
    assert_eq!(
        why["result"]["value"],
        json!({ "kind": "str", "labels": ["private"], "value": "2" })
    );
    assert_eq!(why["result"]["output"], json!(["copied"]));
    let locked = json_of(&wyrd(&dir, &with(&asked, &["--keys", "empty"])));
    assert!(locked["result"]["value"]["sealed"]
        .as_str()
        .unwrap()
        .starts_with("keyed:"));
    assert_eq!(locked["result"]["output"], Value::Null);
    let text = stdout(&wyrd(
        &dir,
        &["why", "run.wyj", "--result", "--keys", "empty"],
    ));
    assert!(
        text.contains("returned a value that is sealed; what it printed is sealed"),
        "{text}"
    );

    // From the ledgers: the file is held to what the run wrote by the keyed hash, which
    // only the key computes. Without it, the answer is the newest run that wrote the
    // file, and it says it cannot tell whether the file is as that run left it.
    let asked = ["--json", "why", "--output", "out/copy.txt"];
    let found = json_of(&wyrd(&dir, &asked));
    assert_eq!(
        found["found"],
        json!({ "ledgers": 1, "file": "as-written" })
    );
    let untold = json_of(&wyrd(&dir, &with(&asked, &["--keys", "empty"])));
    assert_eq!(untold["found"], json!({ "ledgers": 1, "file": "sealed" }));
    let text = stdout(&wyrd(
        &dir,
        &["why", "--output", "out/copy.txt", "--keys", "empty"],
    ));
    assert!(
        text.contains(
            "whether the file is as this run left it cannot be told (`--keys <dir>` names \
             the directory that holds the key)"
        ),
        "{text}"
    );
    // A file changed since is told from one that is not, with the key.
    fs::write(dir.join("out/copy.txt"), "something else").unwrap();
    let changed = json_of(&wyrd(&dir, &asked));
    assert_eq!(changed["found"], json!({ "ledgers": 1, "file": "changed" }));
}

#[test]
fn a_run_that_cannot_keep_a_key_stops_before_anything_labeled_is_recorded() {
    let dir = sandbox("sealed-unkept");
    // A key directory that cannot be made: a file is where it would be.
    fs::write(dir.join("taken"), "not a directory").unwrap();
    let repair = json!({
        "description": "keep the run's key in a directory that can be written",
        "flag": "--keys",
        "value": "<dir>",
    });

    // Recorded to a journal: the run stops at the labeled read, before the read is
    // written down and before anything is sent.
    let flags = ["--record", "run.wyj", "--no-ledger", "--keys", "taken"];
    let out = wyrd(&dir, &labeled(&["--json", "run", "notes.wy"], &flags));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["status"], "error", "{report}");
    let error = report["error"].as_str().unwrap();
    assert!(
        error.contains(
            "a payload that carries a label has to be recorded sealed, and no key could be kept"
        ),
        "{error}"
    );
    assert_eq!(report["repair"], repair);
    assert!(report.get("sealed").is_none(), "{report}");
    assert!(!dir.join("out/copy.txt").exists());
    let journal = read(&dir.join("run.wyj"));
    holds_no_secret("journal", &journal);
    assert!(of_kind(&journal, "key").is_empty());
    assert!(of_kind(&journal, "sealed").is_empty());
    assert!(of_kind(&journal, "end").is_empty());
    let text = stdout(&wyrd(&dir, &labeled(&["run", "notes.wy"], &flags)));
    assert!(
        text.contains(
            "  repair: keep the run's key in a directory that can be written: `--keys <dir>`\n"
        ),
        "{text}"
    );

    // With only the ledger every run writes: the same, as the run's own error.
    let flags = ["--keys", "taken"];
    let out = wyrd(&dir, &labeled(&["--json", "run", "notes.wy"], &flags));
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["status"], "error", "{report}");
    assert_eq!(report["repair"], repair);
    assert!(report["ledger"]["error"]
        .as_str()
        .unwrap()
        .contains("no key could be kept"));
    assert!(!dir.join("out/copy.txt").exists());
    let ledger = read(&dir.join(LEDGER));
    holds_no_secret("ledger", &ledger);
    assert!(keyed_names(&ledger).is_empty());

    // A run that records nothing needs no key: it runs as it always did.
    let flags = ["--no-ledger", "--keys", "taken"];
    let out = wyrd(&dir, &labeled(&["run", "notes.wy"], &flags));
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(read(&dir.join("out/copy.txt")), PRIVATE.to_uppercase());
    assert!(!stdout(&out).contains("sealed:"), "{}", stdout(&out));
}

#[test]
fn shred_says_who_and_under_what_authority_or_does_nothing() {
    let (dir, id) = recorded("sealed-unsaid");
    let before = read(&dir.join("run.wyj"));
    let key = dir.join(key_path(&id));
    let refusals: [(&[&str], &str); 5] = [
        (&[], "unsaid"),
        (&["--as", "human:satchel"], "unsaid"),
        (&["--as", "human:satchel", "--authority", " "], "unsaid"),
        (
            &["--as", "nobody at all", "--authority", "request 41"],
            "principal",
        ),
        (
            &[
                "--as",
                "human:satchel",
                "--authority",
                "request 41",
                "--keys",
                "empty",
            ],
            "no-key",
        ),
    ];
    for (flags, why) in refusals {
        let out = wyrd(
            &dir,
            &with(&["--json", "journal", "shred", "run.wyj"], flags),
        );
        assert_eq!(out.status.code(), Some(1), "{flags:?}: {}", stdout(&out));
        let report = json_of(&out);
        assert_eq!(report["schema"], "wyrd.journal.shred.v0");
        assert_eq!(report["ok"], false);
        assert_eq!(report["status"], "refused");
        assert_eq!(report["why"], why, "{flags:?}: {report}");
        // Nothing was destroyed, and nothing was written.
        assert!(key.is_file(), "{flags:?}");
        assert_eq!(read(&dir.join("run.wyj")), before, "{flags:?}");
        assert!(!dir.join(format!(".wyrd/keys/{id}.shredding")).exists());
        match why {
            "unsaid" if flags.is_empty() => {
                assert_eq!(report["repair"]["flags"], json!(["--as", "--authority"]));
            }
            "no-key" => {
                assert_eq!(report["repair"]["flag"], "--keys", "{report}");
            }
            _ => {}
        }
    }
    let text = stdout(&wyrd(&dir, &["journal", "shred", "run.wyj"]));
    assert_eq!(
        text,
        "run.wyj: not shredded: a tombstone says who destroyed the key and under what \
         authority: say both, with `--as <principal>` and `--authority <text>`. Nothing was \
         done\n\n"
    );
}

#[test]
fn shred_destroys_the_key_and_the_record_says_so() {
    let (dir, id) = recorded("sealed-shred");
    let before = read(&dir.join("run.wyj"));
    let key = dir.join(key_path(&id));
    // A second name for the key file, outside the key directory, to see what the file
    // itself holds afterwards. It is the same file and not a copy: a copy would hold the
    // key still, which is what destroying a file cannot reach.
    let same_file = dir.join("the-key-file-by-another-name");
    let held = fs::metadata(&key).expect("the key file").len();
    fs::hard_link(&key, &same_file).expect("a second name for the key file");
    let out = wyrd(
        &dir,
        &with(&["--json", "journal", "shred", "run.wyj"], &SAID),
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json_of(&out);
    assert_eq!(report["schema"], "wyrd.journal.shred.v0");
    assert_eq!(report["ok"], true);
    assert_eq!(report["status"], "shredded", "{report}");
    assert_eq!(report["key"], id);
    assert_eq!(report["destroyed"], json!(key_path(&id)));
    assert!(!key.exists());
    // It was overwritten before it was deleted: under its other name the file holds
    // zeros, as many bytes as the key file held, and nothing of the key.
    let left = fs::read(&same_file).expect("the file, by its other name");
    assert_eq!(u64::try_from(left.len()).ok(), Some(held));
    assert!(
        left.iter().all(|byte| *byte == 0),
        "the key file was deleted with the key still in it"
    );
    let tombstone = &report["tombstone"];
    assert_eq!(tombstone["key"], id);
    assert_eq!(tombstone["by"], "human:satchel");
    assert_eq!(tombstone["authority"], "retention policy 7, request 41");
    assert_eq!(tombstone["payloads"], 4);
    assert_eq!(tombstone["labels"], json!(["private"]));
    assert_eq!(tombstone["wyrd"], env!("CARGO_PKG_VERSION"));
    assert!(tombstone["at_ms"].as_i64().unwrap() > 0);
    // The run's other record names the same key, and the report names the command that
    // marks it.
    assert_eq!(
        report["also"],
        json!([{ "path": LEDGER, "command": format!("wyrd journal shred {LEDGER}") }])
    );

    // The record is what it was and one record longer: nothing in it was rewritten, and
    // its chain covers the tombstone.
    let after = read(&dir.join("run.wyj"));
    assert!(after.starts_with(&before));
    let last = records(&after).pop().unwrap();
    assert_eq!(last["kind"], "tombstone");
    for field in [
        "key",
        "at_ms",
        "by",
        "authority",
        "payloads",
        "labels",
        "wyrd",
    ] {
        assert_eq!(last[field], tombstone[field], "{field}");
    }
    let verified = json_of(&wyrd(&dir, &["--json", "journal", "verify", "run.wyj"]));
    assert_eq!(verified["ok"], true, "{verified}");
    assert_eq!(verified["records"], records(&before).len() + 1);
    assert_eq!(verified["head"], report["head"]);
    assert_eq!(verified["shredded"], true);
    assert_eq!(verified["tombstone"], *tombstone);
    assert_eq!(verified["opened"], Value::Null);
    assert_eq!(verified["key_kept"], Value::Null);
    assert_eq!(verified["key_destroyed"]["in_record"], true);

    // A replay stops at the first payload it cannot read, and says why. Nothing repairs
    // it: that is what destroying the key is for.
    let out = wyrd(&dir, &["--json", "replay", "run.wyj"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let stopped = json_of(&out);
    assert_eq!(stopped["status"], "sealed");
    assert_eq!(stopped["sealed"]["at"], "event 5");
    assert_eq!(stopped["sealed"]["shredded"], true);
    assert_eq!(stopped["sealed"]["repair"], Value::Null);
    let reason = stopped["sealed"]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with(&format!("its key `{id}` was destroyed "))
            && reason.ends_with(
                " by human:satchel, under: retention policy 7, request 41. What it sealed \
                 cannot be read again"
            ),
        "{reason}"
    );
    let shown = json_of(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"]));
    assert_eq!(shown["tombstone"], *tombstone);
    assert!(shown["end"]["value"]["sealed"].is_string(), "{shown}");
}

#[test]
fn what_shred_reports_says_what_destroying_a_file_does_not_show() {
    let (dir, id) = recorded("sealed-shred-text");
    let text = stdout(&wyrd(&dir, &with(&["journal", "shred", "run.wyj"], &SAID)));
    assert!(
        text.starts_with(&format!(
            "run.wyj: the key file {} was overwritten and deleted\ntombstone: 4 sealed \
             payloads carrying {{private}}, under the key `{id}`, destroyed ",
            key_path(&id)
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "without the key, what was sealed cannot be read, and a keyed hash cannot be held \
             against a guess. A copy of the key file (a backup, a synced folder, a filesystem \
             that keeps old blocks) is not reached, and what the record keeps in the clear is \
             still in it: paths, sizes, times, label names\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{LEDGER} names the same key and does not say it was destroyed: `wyrd journal \
             shred {LEDGER}` marks it\n"
        )),
        "{text}"
    );
    let text = stdout(&wyrd(&dir, &["journal", "verify", "run.wyj"]));
    assert!(
        text.contains("by human:satchel, under: retention policy 7, request 41. What was sealed cannot be read again\n"),
        "{text}"
    );
}

#[test]
fn the_run_s_other_record_is_marked_from_what_was_said_then() {
    let (dir, id, report) = shredded("sealed-marked");
    // The ledger holds no tombstone yet. The key directory says the key was destroyed,
    // and the reports of the ledger say so, and name the command that writes it down.
    let out = wyrd(&dir, &["--json", "journal", "verify", LEDGER]);
    assert!(out.status.success(), "{}", stdout(&out));
    let unmarked = json_of(&out);
    assert_eq!(unmarked["shredded"], false);
    assert_eq!(
        unmarked["key_destroyed"],
        json!({
            "at_ms": report["tombstone"]["at_ms"],
            "by": "human:satchel",
            "authority": "retention policy 7, request 41",
            "in_record": false,
        })
    );
    let text = stdout(&wyrd(&dir, &["journal", "verify", LEDGER]));
    assert!(
        text.contains(&format!(
            "This record does not say so yet: `wyrd journal shred {LEDGER}` writes its \
             tombstone\n"
        )),
        "{text}"
    );
    let asked = ["--json", "why", "--output", "out/copy.txt"];
    let untold = json_of(&wyrd(&dir, &asked));
    assert_eq!(untold["found"], json!({ "ledgers": 1, "file": "shredded" }));

    // Marking it needs nothing said again: who destroyed the key, when, and under what
    // authority are what was said when it was destroyed.
    let out = wyrd(&dir, &["--json", "journal", "shred", LEDGER]);
    assert!(out.status.success(), "{}", stdout(&out));
    let marked = json_of(&out);
    assert_eq!(marked["status"], "marked", "{marked}");
    assert_eq!(marked["destroyed"], Value::Null);
    assert_eq!(marked["also"], json!([]));
    for field in ["key", "at_ms", "by", "authority", "labels", "payloads"] {
        assert_eq!(
            marked["tombstone"][field], report["tombstone"][field],
            "{field}"
        );
    }
    let verified = json_of(&wyrd(&dir, &["--json", "journal", "verify", LEDGER]));
    assert_eq!(verified["ok"], true, "{verified}");
    assert_eq!(verified["shredded"], true);
    assert_eq!(verified["key"], id);

    // Shredding either again does nothing, and says so.
    for file in ["run.wyj", LEDGER] {
        let before = read(&dir.join(file));
        let out = wyrd(&dir, &["--json", "journal", "shred", file]);
        assert!(out.status.success(), "{}", stdout(&out));
        let again = json_of(&out);
        assert_eq!(again["status"], "already", "{file}: {again}");
        assert_eq!(again["destroyed"], Value::Null);
        assert_eq!(read(&dir.join(file)), before, "{file}");
    }
    let text = stdout(&wyrd(&dir, &["journal", "shred", "run.wyj"]));
    assert!(
        text.starts_with("run.wyj: its key was destroyed already; nothing was done\n"),
        "{text}"
    );
}

#[test]
fn a_key_put_back_contradicts_the_tombstone_and_is_destroyed_again() {
    let (dir, id) = recorded("sealed-put-back");
    let key = dir.join(key_path(&id));
    // A copy of the key file, as a backup would hold it.
    let copy = fs::read(&key).unwrap();
    let out = wyrd(&dir, &with(&["journal", "shred", "run.wyj"], &SAID));
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(!key.exists());

    // The copy comes back. The record says its key was destroyed, and a check of it now
    // fails and says where the key is; nothing is read with it.
    fs::write(&key, &copy).unwrap();
    for file in ["run.wyj", LEDGER] {
        let out = wyrd(&dir, &["--json", "journal", "verify", file]);
        assert_eq!(out.status.code(), Some(1), "{file}: {}", stdout(&out));
        let contradicted = json_of(&out);
        assert_eq!(contradicted["ok"], false, "{file}");
        assert_eq!(contradicted["key_kept"], json!(key_path(&id)), "{file}");
        assert_eq!(contradicted["opened"], Value::Null, "{file}");
    }
    let text = stdout(&wyrd(&dir, &["journal", "verify", "run.wyj"]));
    assert!(
        text.contains(&format!(
            "  yet the key file {} is there: a copy was kept or put back, and whoever holds \
             it reads what was sealed. `wyrd journal shred run.wyj` destroys it\n",
            key_path(&id)
        )),
        "{text}"
    );
    let out = wyrd(&dir, &["--json", "replay", "run.wyj"]);
    assert_eq!(json_of(&out)["status"], "sealed");

    // Shredding the record again destroys the copy, under what was said the first time.
    let before = read(&dir.join("run.wyj"));
    let out = wyrd(&dir, &["--json", "journal", "shred", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let again = json_of(&out);
    assert_eq!(again["status"], "already", "{again}");
    assert_eq!(again["destroyed"], json!(key_path(&id)));
    assert!(!key.exists());
    assert_eq!(read(&dir.join("run.wyj")), before);
    let out = wyrd(&dir, &["journal", "verify", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // The same through the ledger, which holds no tombstone yet: the copy is destroyed
    // and the ledger is given its tombstone.
    fs::write(&key, &copy).unwrap();
    let out = wyrd(&dir, &["--json", "journal", "shred", LEDGER]);
    assert!(out.status.success(), "{}", stdout(&out));
    let marked = json_of(&out);
    assert_eq!(marked["status"], "shredded", "{marked}");
    assert_eq!(marked["destroyed"], json!(key_path(&id)));
    assert!(!key.exists());
}

#[test]
fn a_file_that_is_not_the_record_s_key_is_never_taken_for_it() {
    let (dir, id) = recorded("sealed-wrong-key");
    let other = record(&dir, "other.wyj");
    let key = dir.join(key_path(&id));
    // Another run's key, under this run's key's name.
    let another = fs::read(dir.join(key_path(&other))).unwrap();
    fs::write(&key, &another).unwrap();

    // Nothing is read with it: the check fails and says why, and a replay does not start.
    let out = wyrd(&dir, &["--json", "journal", "verify", "run.wyj"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let verified = json_of(&out);
    assert_eq!(verified["ok"], false);
    assert_eq!(verified["opened"], Value::Null);
    let why = verified["unopened"].as_str().unwrap();
    assert!(
        why.contains(&format!("does not hold the key `{id}`: it holds another")),
        "{why}"
    );
    let out = wyrd(&dir, &["--json", "replay", "run.wyj"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert_eq!(json_of(&out)["status"], "key");

    // And it is not destroyed in the key's place: a tombstone never speaks of a key that
    // was not the one destroyed.
    let before = read(&dir.join("run.wyj"));
    let out = wyrd(
        &dir,
        &with(&["--json", "journal", "shred", "run.wyj"], &SAID),
    );
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let refused = json_of(&out);
    assert_eq!(refused["why"], "wrong-key", "{refused}");
    assert_eq!(fs::read(&key).unwrap(), another);
    assert_eq!(read(&dir.join("run.wyj")), before);

    // The other run's record is untouched by any of it, and reads with its own key.
    let out = wyrd(&dir, &["replay", "other.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // After the real key is destroyed, a file of another key under its name is left
    // alone: it is not the key, so nothing says the tombstone is contradicted.
    let (dir, id, _) = shredded("sealed-wrong-key-after");
    let other = record(&dir, "other.wyj");
    let key = dir.join(key_path(&id));
    let another = fs::read(dir.join(key_path(&other))).unwrap();
    fs::write(&key, &another).unwrap();
    let out = wyrd(&dir, &["--json", "journal", "verify", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(json_of(&out)["key_kept"], Value::Null);
    let out = wyrd(&dir, &["--json", "journal", "shred", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(json_of(&out)["destroyed"], Value::Null);
    assert_eq!(fs::read(&key).unwrap(), another);
}

#[test]
fn a_record_that_seals_nothing_has_no_key_to_destroy() {
    let dir = sandbox("sealed-nothing");
    let args = with(&["run", "notes.wy"], &GRANTS);
    let out = wyrd(&dir, &with(&args, &["--record", "plain.wyj"]));
    assert!(out.status.success(), "{}", stdout(&out));
    let before = read(&dir.join("plain.wyj"));
    for file in ["plain.wyj", LEDGER] {
        let out = wyrd(&dir, &with(&["--json", "journal", "shred", file], &SAID));
        assert_eq!(out.status.code(), Some(1), "{file}: {}", stdout(&out));
        let refused = json_of(&out);
        assert_eq!(refused["status"], "refused", "{file}");
        assert_eq!(refused["why"], "unsealed", "{file}: {refused}");
        assert_eq!(refused["repair"], Value::Null, "{file}");
    }
    assert_eq!(read(&dir.join("plain.wyj")), before);
    // Its reports say nothing of sealing: they are what they were.
    let verified = json_of(&wyrd(&dir, &["--json", "journal", "verify", "plain.wyj"]));
    assert_eq!(verified["key"], Value::Null);
    assert_eq!(verified["sealed"], 0);
    assert_eq!(verified["shredded"], false);
    let text = stdout(&wyrd(&dir, &["journal", "verify", "plain.wyj"]));
    assert!(!text.contains("sealed"), "{text}");
    // A file that is not a journal at all is refused as broken, and nothing is written.
    fs::write(dir.join("notes.txt"), "not a journal\n").unwrap();
    let out = wyrd(
        &dir,
        &with(&["--json", "journal", "shred", "notes.txt"], &SAID),
    );
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert_eq!(json_of(&out)["why"], "broken");
    assert_eq!(read(&dir.join("notes.txt")), "not a journal\n");
}

#[test]
fn a_sealed_preview_is_executed_only_with_its_key() {
    let dir = sandbox("sealed-preview");
    let flags = ["--preview", "p.wyj", "--no-ledger"];
    let out = wyrd(&dir, &labeled(&["--json", "run", "notes.wy"], &flags));
    assert!(out.status.success(), "{}", stdout(&out));
    let previewed = json_of(&out);
    let id = previewed["sealed"]["key"].as_str().unwrap().to_string();
    // The preview holds what the act would send, sealed, and nothing was written.
    let preview = read(&dir.join("p.wyj"));
    holds_no_secret("preview", &preview);
    assert_eq!(of_kind(&preview, "key")[0]["id"], id);
    assert!(!dir.join("out/copy.txt").exists());

    // Without its key it is not executed, and nothing is done.
    let out = wyrd(
        &dir,
        &[
            "--json",
            "run",
            "--execute",
            "p.wyj",
            "--no-ledger",
            "--keys",
            "empty",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let refused = json_of(&out);
    assert_eq!(refused["status"], "not-executed", "{refused}");
    assert_eq!(refused["repair"]["flag"], "--keys");
    assert!(!dir.join("out/copy.txt").exists());

    // With it, the act is performed. The execution is a run of its own, recorded under a
    // key of its own.
    let out = wyrd(
        &dir,
        &[
            "--json",
            "run",
            "--execute",
            "p.wyj",
            "--record",
            "e.wyj",
            "--no-ledger",
        ],
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let executed = json_of(&out);
    assert_eq!(read(&dir.join("out/copy.txt")), PRIVATE.to_uppercase());
    let execution = read(&dir.join("e.wyj"));
    holds_no_secret("execution's journal", &execution);
    let own = executed["sealed"]["key"].as_str().unwrap();
    assert_ne!(own, id);
    assert_eq!(of_kind(&execution, "key")[0]["id"], own);
    let out = wyrd(&dir, &["replay", "e.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // A preview whose key was destroyed is not executed again, and nothing repairs that.
    let out = wyrd(&dir, &with(&["journal", "shred", "p.wyj"], &SAID));
    assert!(out.status.success(), "{}", stdout(&out));
    fs::remove_file(dir.join("out/copy.txt")).unwrap();
    let out = wyrd(
        &dir,
        &["--json", "run", "--execute", "p.wyj", "--no-ledger"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let refused = json_of(&out);
    assert_eq!(refused["status"], "not-executed", "{refused}");
    assert_eq!(refused["repair"], Value::Null);
    assert!(refused["reason"]
        .as_str()
        .unwrap()
        .contains("was destroyed"));
    assert!(!dir.join("out/copy.txt").exists());
}

/// Read three private numbers, write each doubled, and give back their sum.
const DURABLE: &str = r#"module m

durable fn main(fs: Fs) -> Int uses { io.fs.read, io.fs.write, io.print } {
    var total = 0
    for i in range(0, 3) {
        let n = match fs.read("in/" ++ i ++ ".txt") {
            Ok(text) -> text.trim().to_int().unwrap_or(0),
            Err(why) -> 0,
        }
        match fs.write("out/" ++ i ++ ".txt", "" ++ (n * 2)) {
            Ok(done) -> io.print("wrote " ++ i),
            Err(why) -> io.print("could not write " ++ i),
        }
        total += n
    }
    total
}
"#;

#[test]
fn a_sealed_durable_run_resumes_only_with_its_key() {
    let dir = sandbox("sealed-durable");
    fs::create_dir_all(dir.join("in")).unwrap();
    for (i, n) in [3, 13, 23].iter().enumerate() {
        fs::write(dir.join(format!("in/{i}.txt")), format!("{n}\n")).unwrap();
    }
    fs::write(dir.join("prog.wy"), DURABLE).unwrap();
    let run = [
        "run",
        "prog.wy",
        "--grant",
        "fs.read=in",
        "--grant",
        "fs.write=out",
        "--label",
        "private=fs:in",
        "--clear",
        "private=fs:out",
        "--no-ledger",
        "--durable",
        "whole.wyj",
    ];
    let out = wyrd(&dir, &run);
    assert!(out.status.success(), "{}", stdout(&out));
    let whole = read(&dir.join("whole.wyj"));
    let id = of_kind(&whole, "key")[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let lines: Vec<&str> = whole.lines().collect();
    let named = lines
        .iter()
        .position(|line| line.contains(r#""kind":"key""#))
        .unwrap();
    let header = lines
        .iter()
        .position(|line| line.contains(r#""kind":"run""#))
        .unwrap();

    // The run, stopped after each of its records, and resumed: each comes to the end it
    // would have had, under one key, and its journal verifies and replays.
    let mut under_its_key = 0;
    for kept in header + 1..lines.len() {
        let mut cut = lines[..kept].join("\n");
        cut.push('\n');
        fs::write(dir.join("cut.wyj"), &cut).unwrap();
        let out = wyrd(&dir, &["--json", "durable", "resume", "cut.wyj"]);
        let report = json_of(&out);
        assert_eq!(report["status"], "ok", "after line {kept}: {report}");
        assert_eq!(report["value"]["value"], 39, "after line {kept}");
        let resumed = read(&dir.join("cut.wyj"));
        // Every read and every write is recorded sealed, whichever run made it.
        for event in of_kind(&resumed, "event") {
            let payload = match event["op"].as_str().unwrap() {
                "fs.read" => &event["result"]["ok"],
                "fs.write" => &event["args"]["text"],
                _ => continue,
            };
            assert!(
                payload.as_str().unwrap().starts_with("keyed:"),
                "after line {kept}: {event}"
            );
        }
        let keys = of_kind(&resumed, "key");
        assert_eq!(keys.len(), 1, "after line {kept}");
        // A journal that named its key before it stopped goes on under that key. One
        // that had not is given a key as it goes on.
        if kept > named {
            assert_eq!(keys[0]["id"], id, "after line {kept}");
            assert_eq!(report["sealed"]["key"], id, "after line {kept}");
            under_its_key += 1;
        } else {
            assert_ne!(keys[0]["id"], id, "after line {kept}");
        }
        let verified = json_of(&wyrd(&dir, &["--json", "journal", "verify", "cut.wyj"]));
        assert_eq!(verified["ok"], true, "after line {kept}: {verified}");
        assert_eq!(verified["opened"], verified["sealed"], "after line {kept}");
        let replayed = wyrd(&dir, &["replay", "cut.wyj"]);
        assert!(replayed.status.success(), "after line {kept}");
    }
    assert!(under_its_key > 10, "{under_its_key}");

    // Without its key a journal that names one does not go on, and is left as it was.
    let mut cut = lines[..=named + 2].join("\n");
    cut.push('\n');
    fs::write(dir.join("cut.wyj"), &cut).unwrap();
    let out = wyrd(
        &dir,
        &["--json", "durable", "resume", "cut.wyj", "--keys", "empty"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let refused = json_of(&out);
    assert_eq!(refused["status"], "not-resumed", "{refused}");
    assert_eq!(refused["why"], "sealed");
    assert_eq!(read(&dir.join("cut.wyj")), cut);
}

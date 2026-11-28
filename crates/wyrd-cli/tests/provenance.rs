//! M10's acceptance tests, against the built binary: authorship on the record (§6.5),
//! principals with their lineage (§9.5), and grant contexts that stop where trust
//! changes hands (§9.4).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use wyrd_store::authorship::{text_hash, Log};

fn wyrd(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wyrd"));
    command.current_dir(dir);
    command
}

/// A fresh, empty directory for one test, beneath the build's temporary directory.
fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the sandbox");
    dir
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create directories");
    fs::write(path, text).expect("write the file");
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout should be JSON ({e}): {}", stdout(out)))
}

const WEATHER: &str = "module weather

// The observation for a site, from the weather service.
fn fetch_obs(site: Str, net: Net) -> Result uses { io.net } = ???

fn assess(temp: Float) -> Str {
    if temp < 0.0 { \"freezing\" } else { \"fine\" }
}

fn main(net: Net) uses { io.net, io.print } {
    match fetch_obs(\"PDX\", net) {
        Ok(obs) -> io.print(assess(obs.get_or(\"temp_c\", 0.0))),
        Err(why) -> io.print(\"no observation: \" ++ why),
    }
}
";

/// The agent's first attempt reaches for a filesystem it was never handed.
const FIRST_TRY: &str = "fn fetch_obs(site: Str, net: Net) -> Result uses { io.net } {
    let cached = fs.read(\"cache/\" ++ site)
    let response = net.get(\"https://api.weather.gov/stations/\" ++ site ++ \"/observations/latest\")?
    json.parse(response.body)
}
";

/// The second, from the first's diagnostics, adds a helper nothing calls.
const SECOND_TRY: &str = "fn fetch_obs(site: Str, net: Net) -> Result uses { io.net } {
    let response = net.get(\"https://api.weather.gov/stations/\" ++ site ++ \"/observations/latest\")?
    json.parse(response.body)
}

fn station_url(site: Str) -> Str {
    \"https://api.weather.gov/stations/\" ++ site
}
";

const TICKET: &str = "Fill `fetch_obs`: fetch the latest observation for a station from \
api.weather.gov and return it parsed. Use only the `Net` capability passed in.\n";

const MODEL: &str = "human:satchel/agent:patchbot/model:claude-x@2026-05";

/// A project with the module adopted as Satchel's, and the patches beside it.
fn project(name: &str) -> PathBuf {
    let dir = sandbox(name);
    put(&dir.join("weather.wy"), WEATHER);
    put(&dir.join("first_try.wy"), FIRST_TRY);
    put(&dir.join("second_try.wy"), SECOND_TRY);
    put(&dir.join("ticket.md"), TICKET);
    let adopted = wyrd(&dir)
        .args(["--json", "admit", "weather.wy", "--author", "human:satchel"])
        .output()
        .unwrap();
    let report = json(&adopted);
    assert_eq!(report["status"], "accepted", "{report}");
    assert_eq!(report["recorded"], 3);
    dir
}

fn admit(dir: &Path, patch: &str) -> Output {
    wyrd(dir)
        .args([
            "--json",
            "admit",
            "weather.wy",
            "--patch",
            patch,
            "--author",
            MODEL,
        ])
        .args(["--instruction", "ticket.md"])
        .output()
        .unwrap()
}

fn store(dir: &Path) -> Log {
    let text = fs::read_to_string(dir.join(".wyrd/store.wys")).expect("a store");
    Log::read(&text).expect("an intact store")
}

#[test]
fn an_accepted_patch_records_its_author_instruction_and_delegation() {
    let dir = project("provenance-admit");
    let hole = store(&dir)
        .admissions()
        .find(|a| a.name == "fetch_obs")
        .expect("the hole was adopted")
        .definition
        .clone();
    let store_before = fs::read(dir.join(".wyrd/store.wys")).unwrap();

    // Beat 1: rejected from the checker's diagnostics, each with its repair, and
    // nothing changes — not the module, not the record.
    let rejected = admit(&dir, "first_try.wy");
    assert_eq!(rejected.status.code(), Some(1));
    let report = json(&rejected);
    assert_eq!(report["schema"], "wyrd.admit.v0");
    assert_eq!(report["status"], "rejected");
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics.iter().all(|d| !d["repair"].is_null()),
        "{report}"
    );
    assert!(
        diagnostics.iter().any(|d| d["code"] == "W0207"),
        "`fs` is not the patch's to use: {report}"
    );
    assert_eq!(fs::read_to_string(dir.join("weather.wy")).unwrap(), WEATHER);
    assert_eq!(fs::read(dir.join(".wyrd/store.wys")).unwrap(), store_before);

    // Beat 2: accepted, and on the record — the model, the agent it worked for, the
    // person the agent worked for, and the instruction it was written against.
    let accepted = admit(&dir, "second_try.wy");
    assert_eq!(accepted.status.code(), Some(0), "{}", stdout(&accepted));
    let report = json(&accepted);
    assert_eq!(report["status"], "accepted");
    assert_eq!(report["author"]["chain"], MODEL);
    assert_eq!(report["instruction"], text_hash(TICKET));
    let changes = report["definitions"].as_array().unwrap();
    let fetch = changes.iter().find(|c| c["name"] == "fetch_obs").unwrap();
    assert_eq!(fetch["change"], "replaced");
    assert_eq!(fetch["replaces"], hole.as_str());
    let helper = changes.iter().find(|c| c["name"] == "station_url").unwrap();
    assert_eq!(helper["change"], "new");

    let log = store(&dir);
    let admission = log
        .latest(fetch["hash"].as_str().unwrap())
        .expect("on the record");
    assert_eq!(admission.author.chain, MODEL);
    assert_eq!(admission.how, "patch");
    assert_eq!(admission.replaces.as_deref(), Some(hole.as_str()));
    assert_eq!(
        log.text(admission.instruction.as_deref().unwrap()),
        Some(TICKET)
    );
    assert!(log.text(&admission.text).unwrap().contains("net.get("));
    // Types are checked where the change states them, and the record says where not.
    assert!(admission
        .verification
        .checked
        .contains(&"stated types".to_string()));
    // Exhaustiveness is checked since M26.
    assert!(admission
        .verification
        .checked
        .contains(&"exhaustiveness".to_string()));
    assert_eq!(
        admission.verification.not_checked,
        ["unstated types", "contracts"]
    );
    // And each class at its grade, as `wyrd verify` states it (M25).
    let obligations = admission.obligations.as_deref().expect("recorded");
    assert!(
        obligations.starts_with("structural: total"),
        "{obligations}"
    );
    assert!(!obligations.contains("proved"), "{obligations}");

    // The module took the patch where the hole was, and kept everything around it.
    let module = fs::read_to_string(dir.join("weather.wy")).unwrap();
    assert!(module.contains("// The observation for a site"), "{module}");
    assert!(module.contains("json.parse(response.body)"), "{module}");
    assert!(!module.contains("???"), "{module}");
    assert!(module.trim_end().ends_with('}'), "{module}");

    // The text face says the same, as the flagship transcript does.
    let dir = project("provenance-admit-text");
    let accepted = wyrd(&dir)
        .args([
            "admit",
            "weather.wy",
            "--patch",
            "second_try.wy",
            "--author",
            MODEL,
        ])
        .args(["--instruction", "ticket.md"])
        .output()
        .unwrap();
    let text = stdout(&accepted);
    assert!(text.starts_with("✓ ACCEPTED"), "{text}");
    assert!(
        text.contains("author:       model:claude-x@2026-05"),
        "{text}"
    );
    assert!(
        text.contains("for:          agent:patchbot, for human:satchel"),
        "{text}"
    );
    assert!(
        text.contains(&format!("instruction:  {}", &text_hash(TICKET)[..8])),
        "{text}"
    );
}

#[test]
fn who_wrote_what_from_main_is_a_store_query() {
    let dir = project("provenance-authors");
    assert_eq!(admit(&dir, "second_try.wy").status.code(), Some(0));
    let authors = |args: &[&str]| {
        let out = wyrd(&dir)
            .args(["--json", "authors", "weather.wy"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
        let report = json(&out);
        assert_eq!(report["schema"], "wyrd.authors.v0");
        report
    };
    let names = |report: &serde_json::Value| -> Vec<String> {
        report["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect()
    };

    // The model wrote two definitions; one of them is reachable from main.
    let by_model = authors(&["--by", "model:claude-x"]);
    assert_eq!(names(&by_model), ["fetch_obs"]);
    assert_eq!(by_model["reachable"], 3);
    assert_eq!(by_model["unrecorded"], 0);
    let admission = &by_model["definitions"][0]["admission"];
    assert_eq!(admission["author"]["chain"], MODEL);
    assert_eq!(admission["instruction"], text_hash(TICKET));

    // A version names exactly that version; a person names everything done for them.
    assert!(names(&authors(&["--by", "model:claude-x@2025-01"])).is_empty());
    assert_eq!(names(&authors(&["--by", "agent:patchbot"])), ["fetch_obs"]);
    assert_eq!(
        names(&authors(&["--by", "human:satchel"])),
        ["fetch_obs", "assess", "main"]
    );

    // An edit made outside `wyrd admit` is not on the record, and says so.
    let module = fs::read_to_string(dir.join("weather.wy")).unwrap();
    put(
        &dir.join("weather.wy"),
        &module.replace("\"freezing\"", "\"below freezing\""),
    );
    let after = authors(&[]);
    assert_eq!(after["unrecorded"], 1);
    let assess = after["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "assess")
        .unwrap();
    assert_eq!(assess["recorded"], false);

    // A record that was changed is refused, not believed.
    let path = dir.join(".wyrd/store.wys");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("patchbot", "patchbat")).unwrap();
    let out = wyrd(&dir).args(["authors", "weather.wy"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).contains("the store is broken at entry"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn the_delegate_example_says_who_did_what() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let out = wyrd(root)
        // From the repository's root, so it writes no ledger there (M28).
        .args(["--json", "run", "--no-ledger", "examples/delegate.wy"])
        .args(["--grant", "fs.read=examples/data", "--as", "human:satchel"])
        .output()
        .unwrap();
    let report = json(&out);
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["principal"], "human:satchel");
    let output = report["output"].as_array().unwrap();
    assert!(
        output[0].as_str().unwrap().ends_with("as human:satchel"),
        "{report}"
    );
    assert_eq!(output[1], "counted 4 sites, as human:satchel/agent:analyst");
}

const DELEGATE: &str = "module delegate

fn load(path: Str, fs: Fs) -> Str uses { io.fs.read } {
    fs.read(path).unwrap_or(\"\")
}

fn main(me: Principal, fs: Fs) uses { io.fs.read, io.print } {
    let bot = me.derive(\"agent:summarizer\")
    grant { fs: fs.read_only() } in {
        io.print(\"brief: \" ++ load(\"data/brief.txt\"))
        as bot {
            io.print(\"numbers: \" ++ load(\"data/numbers.txt\"))
        }
    }
}
";

#[test]
fn a_grant_context_does_not_cross_into_code_running_as_another_principal() {
    let dir = sandbox("provenance-grant");
    put(&dir.join("delegate.wy"), DELEGATE);
    put(&dir.join("data/brief.txt"), "quarterly summary");
    put(&dir.join("data/numbers.txt"), "1 2 3");

    // Rejected where the call inside `as` leans on the grant outside it.
    let checked = wyrd(&dir)
        .args(["--json", "check", "delegate.wy"])
        .output()
        .unwrap();
    assert_eq!(checked.status.code(), Some(1));
    let report = json(&checked);
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    let crossing = &diagnostics[0];
    assert_eq!(crossing["code"], "W2109");
    let refused = wyrd(&dir)
        .args(["run", "delegate.wy", "--grant", "fs.read=data"])
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(stdout(&refused).contains("W2109"), "{}", stdout(&refused));

    // The repair writes the argument out, and then it checks and runs.
    let repair = &crossing["repair"];
    let start = usize::try_from(repair["span"]["start"].as_u64().unwrap()).unwrap();
    let end = usize::try_from(repair["span"]["end"].as_u64().unwrap()).unwrap();
    let replacement = repair["replacement"].as_str().unwrap();
    let repaired = format!("{}{replacement}{}", &DELEGATE[..start], &DELEGATE[end..]);
    assert!(
        repaired.contains("load(\"data/numbers.txt\", fs: fs.read_only())"),
        "{repaired}"
    );
    put(&dir.join("delegate.wy"), &repaired);

    // What runs is the explicit passing the grant stands for.
    let elaborated = wyrd(&dir)
        .args(["--json", "elaborate", "delegate.wy"])
        .output()
        .unwrap();
    let report = json(&elaborated);
    assert_eq!(report["schema"], "wyrd.elaborate.v0");
    let text = report["elaborated"].as_str().unwrap();
    assert!(text.contains("let fs_grant = fs.read_only()"), "{text}");
    assert!(
        text.contains("load(\"data/brief.txt\", fs: fs_grant)"),
        "{text}"
    );
    assert!(!text.contains("grant {"), "{text}");

    let ran = wyrd(&dir)
        .args([
            "run",
            "delegate.wy",
            "--grant",
            "fs.read=data",
            "--as",
            "human:satchel",
        ])
        .args(["--record", "run.wyj"])
        .output()
        .unwrap();
    assert_eq!(ran.status.code(), Some(0), "{}", stdout(&ran));
    assert!(stdout(&ran).contains("numbers: 1 2 3"), "{}", stdout(&ran));

    // On the record: the person read the brief, the agent read the numbers.
    let shown = wyrd(&dir)
        .args(["--json", "journal", "show", "run.wyj"])
        .output()
        .unwrap();
    let report = json(&shown);
    assert_eq!(report["run"]["principal"]["chain"], "human:satchel");
    let reads: Vec<(String, String)> = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["op"] == "fs.read")
        .map(|e| {
            (
                e["provenance"]["target"].as_str().unwrap().to_string(),
                e["provenance"]["principal"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        reads,
        [
            ("data/brief.txt".to_string(), "human:satchel".to_string()),
            (
                "data/numbers.txt".to_string(),
                "human:satchel/agent:summarizer".to_string()
            ),
        ]
    );
}

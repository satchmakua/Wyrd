//! The flagship demonstration (§1.5, Appendix A), end to end against the built binary,
//! on the interpreter: a change is rejected because it reaches for authority its routine
//! was not handed, revised from the diagnostic, admitted on the record with its author's
//! chain, run recorded, replayed offline, and explained by `wyrd why`.
//!
//! The beats are data (`examples/flagship/beats.txt`), run in order by the script beside
//! them and by this test, which holds what they print to the published transcript. The
//! model's two turns are scripted: they are the patch files in that directory. Then the
//! ways to skip a beat — a change that was not repaired, a grant the operator did not
//! give, a journal that was edited — each stop where they should.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const AGENT: &str = "human:satchel/agent:patchbot/model:scripted@1";

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/flagship")
}

fn wyrd(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wyrd"));
    command.current_dir(dir);
    command
}

/// A fresh copy of the demonstration's project, beneath the build's temporary directory.
fn stage(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data/obs")).expect("create the stage");
    for file in [
        "forecast.wy",
        "ticket.md",
        "patch-1.wy",
        "patch-2.wy",
        "data/obs/PDX.txt",
    ] {
        fs::copy(example().join(file), dir.join(file)).unwrap_or_else(|_| panic!("copy {file}"));
    }
    dir
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn json(dir: &Path, args: &[&str]) -> (Value, Option<i32>) {
    let out = wyrd(dir)
        .arg("--json")
        .args(args)
        .output()
        .expect("spawn wyrd");
    let value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "`wyrd --json {args:?}` should print JSON ({e}): {}",
            text(&out)
        )
    });
    (value, out.status.code())
}

/// One line of `beats.txt`: a heading, or a beat with the exit code it gives.
enum Line {
    Heading(String),
    Beat {
        name: String,
        exit: i32,
        args: Vec<String>,
    },
}

fn beats() -> Vec<Line> {
    let listed = fs::read_to_string(example().join("beats.txt")).expect("beats.txt");
    listed
        .lines()
        .filter_map(|line| {
            if line.starts_with("##") {
                return Some(Line::Heading(line.to_string()));
            }
            if line.starts_with('#') || line.trim().is_empty() {
                return None;
            }
            let mut words = line.split(' ');
            let name = words.next()?.to_string();
            let exit = words.next()?.parse().expect("an exit code");
            Some(Line::Beat {
                name,
                exit,
                args: words.map(str::to_string).collect(),
            })
        })
        .collect()
}

/// Replace the `len` hexadecimal digits after each `prefix` with `mask`.
fn mask_after(text: &str, prefix: &str, len: usize, mask: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let after = at + prefix.len();
        out.push_str(&rest[..after]);
        let digits = rest[after..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .count();
        if digits == len {
            out.push_str(mask);
            rest = &rest[after + len..];
        } else {
            rest = &rest[after..];
        }
    }
    out.push_str(rest);
    out
}

/// What a beat printed, with what differs from one run or machine to the next masked:
/// the directory it ran in, and the hashes that cover a time (the journal's head and
/// the store's). Every other hash is of content and is the same everywhere.
fn normalized(printed: &str, dir: &Path) -> String {
    let slashed = printed.replace("\r\n", "\n").replace('\\', "/");
    let dir = dir.to_string_lossy().replace('\\', "/");
    let real = fs::canonicalize(dir.as_str()).map_or_else(
        |_| dir.clone(),
        |real| real.to_string_lossy().replace('\\', "/"),
    );
    let real = real.trim_start_matches("//?/").to_string();
    let mut out = slashed.replace(&real, "<dir>").replace(&dir, "<dir>");
    // The store's heads first: the journal's short head is written the same way.
    out = mask_after(&out, "store head ", 16, "<store>");
    out = mask_after(&out, ".wyrd (head ", 16, "<store>");
    out = mask_after(&out, "head ", 64, "<journal>");
    out = mask_after(&out, "(head ", 16, "<journal>");
    out
}

/// Run every beat in `dir`, in order, each with the exit code the demonstration says,
/// and give back the transcript.
fn play(dir: &Path) -> String {
    let mut transcript = String::new();
    for line in beats() {
        match line {
            Line::Heading(heading) => {
                if !transcript.is_empty() {
                    transcript.push('\n');
                }
                transcript.push_str(&heading);
                transcript.push('\n');
            }
            Line::Beat { name, exit, args } => {
                let out = wyrd(dir).args(&args).output().expect("spawn wyrd");
                let printed = text(&out);
                assert_eq!(
                    out.status.code(),
                    Some(exit),
                    "beat `{name}` should exit {exit}:\n{printed}"
                );
                let _ = writeln!(transcript, "$ wyrd {}", args.join(" "));
                transcript.push_str(normalized(&printed, dir).trim_end());
                transcript.push('\n');
            }
        }
    }
    transcript
}

#[test]
fn the_demonstration_runs_end_to_end_as_its_transcript_says() {
    let dir = stage("flagship");
    let transcript = play(&dir);
    let published = example().join("transcript.txt");
    // Set WYRD_BLESS to write the transcript from what the beats print now.
    if std::env::var_os("WYRD_BLESS").is_some() {
        fs::write(&published, &transcript).expect("write the transcript");
    }
    let expected = fs::read_to_string(&published)
        .expect("examples/flagship/transcript.txt")
        .replace("\r\n", "\n");
    assert_eq!(
        transcript, expected,
        "the demonstration no longer prints its published transcript; if the change is \
         meant, run this test with WYRD_BLESS=1 and read the difference"
    );
    // The five beats are all in it.
    for beat in [
        "✗ REJECTED",
        "✓ ACCEPTED  patch-2.wy into forecast.wy",
        "main -> PDX: freezing (4 readings)",
        "the same 6 interactions, output, and result as the recorded run",
        "why `out/forecast.txt`",
    ] {
        assert!(
            transcript.contains(beat),
            "the transcript has `{beat}`:\n{transcript}"
        );
    }
    // And the routine did what the transcript says it did.
    assert_eq!(
        fs::read_to_string(dir.join("out/forecast.txt")).unwrap(),
        "PDX: freezing (4 readings)\n"
    );
}

#[test]
fn the_change_is_rejected_then_accepted_on_the_record() {
    let dir = stage("flagship-admission");
    let hole = fs::read(dir.join("forecast.wy")).unwrap();
    let (adopted, code) = json(&dir, &["admit", "forecast.wy", "--author", "human:satchel"]);
    assert_eq!(
        (adopted["status"].as_str(), code),
        (Some("accepted"), Some(0))
    );
    let store = fs::read(dir.join(".wyrd/store.wys")).unwrap();

    // Beat 1. Rejected: the patch names a `net` its routine was never handed, every
    // diagnostic says how to repair it, and the repair names the capability. Nothing
    // changed — not the module, not the record.
    let admit = |patch: &str| {
        json(
            &dir,
            &[
                "admit",
                "forecast.wy",
                "--patch",
                patch,
                "--author",
                AGENT,
                "--instruction",
                "ticket.md",
            ],
        )
    };
    let (rejected, code) = admit("patch-1.wy");
    assert_eq!(
        (rejected["status"].as_str(), code),
        (Some("rejected"), Some(1))
    );
    let diagnostics = rejected["diagnostics"].as_array().expect("diagnostics");
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics.iter().all(|d| d["repair"].is_object()),
        "{rejected}"
    );
    let about_net = diagnostics
        .iter()
        .find(|d| d["message"].as_str().is_some_and(|m| m.contains("`net`")))
        .unwrap_or_else(|| panic!("a diagnostic about `net`: {rejected}"));
    let repair = about_net["repair"]["description"].as_str().unwrap();
    assert!(repair.contains("authority arrives as a value"), "{repair}");
    assert!(repair.contains("net: Net"), "{repair}");
    assert_eq!(fs::read(dir.join("forecast.wy")).unwrap(), hole);
    assert_eq!(fs::read(dir.join(".wyrd/store.wys")).unwrap(), store);

    // Beat 2. Accepted, and on the record: the model, the agent it worked for, the
    // person the agent worked for, the instruction it was written against, and what
    // was checked and what was not.
    let (accepted, code) = admit("patch-2.wy");
    assert_eq!(
        (accepted["status"].as_str(), code),
        (Some("accepted"), Some(0))
    );
    assert_eq!(accepted["author"]["chain"], AGENT);
    let change = &accepted["definitions"][0];
    assert_eq!(
        (change["name"].as_str(), change["change"].as_str()),
        (Some("fetch_obs"), Some("replaced"))
    );
    let verification = &accepted["verification"];
    assert!(
        verification["checked"]
            .as_array()
            .is_some_and(|c| c.iter().any(|v| v == "capabilities")),
        "{accepted}"
    );
    assert!(
        verification["not_checked"]
            .as_array()
            .is_some_and(|c| c.iter().any(|v| v == "contracts")),
        "{accepted}"
    );
}

#[test]
fn the_routine_runs_recorded_replays_and_is_explained() {
    let dir = stage("flagship-run");
    let (_, code) = json(&dir, &["admit", "forecast.wy", "--author", "human:satchel"]);
    assert_eq!(code, Some(0));
    let (_, code) = json(
        &dir,
        &[
            "admit",
            "forecast.wy",
            "--patch",
            "patch-2.wy",
            "--author",
            AGENT,
            "--instruction",
            "ticket.md",
        ],
    );
    assert_eq!(code, Some(0));

    // Beat 3. The run, recorded, under exactly what the operator granted.
    let run = [
        "run",
        "forecast.wy",
        "--grant",
        "fs.read=data",
        "--grant",
        "fs.write=out",
        "--as",
        "human:satchel",
        "--record",
        "run.wyj",
    ];
    let (ran, code) = json(&dir, &run);
    assert_eq!(
        (ran["status"].as_str(), code),
        (Some("ok"), Some(0)),
        "{ran}"
    );
    assert_eq!(ran["value"]["value"], "PDX: freezing (4 readings)");
    assert_eq!(ran["principal"], "human:satchel");

    // Beat 4. The journal is intact and replays to the same thing, offline: the data
    // and the output are gone, and nothing is written.
    fs::remove_dir_all(dir.join("data")).unwrap();
    fs::remove_dir_all(dir.join("out")).unwrap();
    let (verified, code) = json(&dir, &["journal", "verify", "run.wyj"]);
    assert_eq!(code, Some(0), "{verified}");
    let (replayed, code) = json(&dir, &["replay", "run.wyj"]);
    assert_eq!(
        (replayed["status"].as_str(), code),
        (Some("replayed"), Some(0)),
        "{replayed}"
    );
    assert!(!dir.join("out").exists(), "a replay touches nothing");

    // Beat 5. The causal answer: the code that ran and who wrote each part of it, what
    // it observed, and the authority it acted under.
    let (why, code) = json(&dir, &["why", "run.wyj", "--output", "out/forecast.txt"]);
    assert_eq!(code, Some(0), "{why}");
    assert_eq!(why["interaction"]["op"], "fs.write");
    let definitions = why["code"]["definitions"].as_array().expect("definitions");
    let author_of = |name: &str| {
        definitions
            .iter()
            .find(|d| d["name"] == name)
            .unwrap_or_else(|| panic!("`{name}` ran: {why}"))["author"]
            .clone()
    };
    assert_eq!(author_of("fetch_obs"), AGENT);
    assert_eq!(author_of("main"), "human:satchel");
    assert_eq!(author_of("assess"), "human:satchel");
    let observed = why["observations"].as_array().expect("observations");
    assert_eq!(observed.len(), 1, "{why}");
    assert!(observed[0]["args"]["real"]
        .as_str()
        .unwrap()
        .ends_with("PDX.txt"));
    assert_eq!(why["authority"]["principal"], "human:satchel");
    assert_eq!(
        why["pinned"]["grants"],
        serde_json::json!(["fs.read=data", "fs.write=out"])
    );
}

#[test]
fn a_change_that_was_not_repaired_does_not_land_and_does_not_run() {
    let dir = stage("flagship-unrepaired");
    let (_, code) = json(&dir, &["admit", "forecast.wy", "--author", "human:satchel"]);
    assert_eq!(code, Some(0));
    // The rejected patch, offered again and again, is rejected each time.
    for _ in 0..2 {
        let (rejected, code) = json(
            &dir,
            &[
                "admit",
                "forecast.wy",
                "--patch",
                "patch-1.wy",
                "--author",
                AGENT,
            ],
        );
        assert_eq!(
            (rejected["status"].as_str(), code),
            (Some("rejected"), Some(1))
        );
    }
    // So the routine is still unwritten, and a run stops at the hole and writes nothing.
    let (ran, code) = json(
        &dir,
        &[
            "run",
            "forecast.wy",
            "--grant",
            "fs.read=data",
            "--grant",
            "fs.write=out",
        ],
    );
    assert_eq!(
        (ran["status"].as_str(), code),
        (Some("error"), Some(1)),
        "{ran}"
    );
    assert!(
        ran["error"]
            .as_str()
            .unwrap()
            .contains("`fetch_obs` is a hole"),
        "{ran}"
    );
    assert!(!dir.join("out/forecast.txt").exists());
}

/// The other way to answer the first diagnostic: take the authority it names, all the
/// way up to the entry point. Admission accepts it — the authority is explicit now —
/// and whether the run gets it is the operator's decision.
const ESCALATED: &str = "fn fetch_obs(site: Str, net: Net) -> Result uses { io.net } {
    let response = net.get(\"https://api.weather.gov/stations/\" ++ site ++ \"/observations\")?
    Ok(response.body.lines().map(fn(line) { line.trim().to_float().unwrap_or(0.0) }))
}

fn main(fs: Fs, net: Net) -> Str uses { io.fs.write, io.net } {
    match fetch_obs(\"PDX\", net) {
        Ok(readings) -> {
            let report = \"PDX: \" ++ assess(readings)
            match fs.write(\"out/forecast.txt\", report ++ \"\\n\") {
                Ok(done) -> report,
                Err(why) -> \"could not write the forecast: \" ++ why,
            }
        },
        Err(why) -> \"no observations: \" ++ why,
    }
}
";

#[test]
fn a_grant_the_operator_did_not_give_stops_the_run_and_names_the_grant() {
    let dir = stage("flagship-ungranted");
    fs::write(dir.join("escalated.wy"), ESCALATED).unwrap();
    let (_, code) = json(&dir, &["admit", "forecast.wy", "--author", "human:satchel"]);
    assert_eq!(code, Some(0));
    let (accepted, code) = json(
        &dir,
        &[
            "admit",
            "forecast.wy",
            "--patch",
            "escalated.wy",
            "--author",
            AGENT,
        ],
    );
    assert_eq!(
        (accepted["status"].as_str(), code),
        (Some("accepted"), Some(0)),
        "{accepted}"
    );

    // Under the grant the routine was given, it does not start: the refusal names the
    // capability, and the flag that would grant it.
    let granted = ["--grant", "fs.read=data", "--grant", "fs.write=out"];
    let out = wyrd(&dir)
        .args(["run", "forecast.wy"])
        .args(granted)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let refusal = text(&out);
    assert!(refusal.contains("W2108"), "{refusal}");
    assert!(
        refusal.contains("this run was not granted `Net`"),
        "{refusal}"
    );
    assert!(refusal.contains("--grant net=api.weather.gov"), "{refusal}");
    assert!(!dir.join("out/forecast.txt").exists());

    // Granted some other host, it starts, and is stopped at the request: the broker
    // refuses the host, names the grant that would allow it, and nothing was sent.
    let out = wyrd(&dir)
        .args(["run", "forecast.wy", "--grant", "net=example.invalid"])
        .args(granted)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let denial = text(&out);
    assert!(denial.contains("W2110"), "{denial}");
    assert!(
        denial.contains("does not authorize host `api.weather.gov`"),
        "{denial}"
    );
    assert!(denial.contains("--grant net=api.weather.gov"), "{denial}");
    assert!(!dir.join("out/forecast.txt").exists());
}

#[test]
fn an_edited_journal_is_refused_at_the_line_that_was_edited() {
    let dir = stage("flagship-edited");
    play(&dir);
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    // The observation the routine read, changed after the fact: freezing made fine.
    let edited = journal.replacen("-2.5", "12.5", 1);
    assert_ne!(edited, journal, "the journal holds what was read");
    fs::write(dir.join("run.wyj"), edited).unwrap();

    let out = wyrd(&dir)
        .args(["journal", "verify", "run.wyj"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("broken"), "{}", text(&out));
    // Neither a replay nor a causal answer is given from a record that does not hold.
    for args in [
        vec!["replay", "run.wyj"],
        vec!["why", "run.wyj", "--output", "out/forecast.txt"],
    ] {
        let out = wyrd(&dir).args(&args).output().unwrap();
        assert_ne!(out.status.code(), Some(0), "{args:?}: {}", text(&out));
        assert!(text(&out).contains("broken"), "{args:?}: {}", text(&out));
    }
}

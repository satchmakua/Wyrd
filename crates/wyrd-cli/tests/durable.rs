//! Durable runs (M22, §13.5), against the built binary: `wyrd run --durable` journals a
//! run as it goes, and `wyrd durable resume` goes on with one that stopped.
//!
//! What it holds the toolchain to:
//! - a run that reaches a `durable fn` is durable or does not start;
//! - a durable run stopped anywhere — after any record, in the middle of writing one, or
//!   killed at random — resumes to the end it would have had: the same result, the same
//!   files, the same interactions with the same provenance, each act made once (a write in
//!   flight is made again, which leaves what one makes);
//! - a resumed run finishes on the definitions it started with, whatever the file says
//!   now;
//! - a request in flight when the run stopped is sent again only when the operator says;
//! - a journal that cannot be resumed says why, with a repair where there is one.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Read `COUNT` numbers, write each doubled, print as it goes, and give back the total.
const PROGRAM: &str = r#"module m

durable fn main(fs: Fs) -> Int uses { io.fs.read, io.fs.write, io.print } {
    var total = 0
    for i in range(0, COUNT) {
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

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_wyrd")
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(binary())
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A directory with the program, `count` numbers to read, and a place to write.
fn sandbox(name: &str, count: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-durable-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("in")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    for i in 0..count {
        fs::write(dir.join(format!("in/{i}.txt")), format!("{}\n", i * 10 + 3)).unwrap();
    }
    fs::write(
        dir.join("prog.wy"),
        PROGRAM.replace("COUNT", &count.to_string()),
    )
    .unwrap();
    dir
}

const GRANTS: [&str; 4] = ["--grant", "fs.read=in", "--grant", "fs.write=out"];

fn durably(dir: &Path, journal: &str) -> Output {
    let mut args = vec!["run", "prog.wy"];
    args.extend(GRANTS);
    args.extend(["--durable", journal]);
    wyrd(dir, &args)
}

/// What `count` numbers come to, and what the program writes for them.
fn expected(count: usize) -> (i64, Vec<String>) {
    let numbers: Vec<i64> = (0..count)
        .map(|i| i64::try_from(i * 10 + 3).unwrap())
        .collect();
    (
        numbers.iter().sum(),
        numbers.iter().map(|n| (n * 2).to_string()).collect(),
    )
}

/// A journal's records, as JSON: every whole one, and not a line a killed run was
/// writing when it stopped.
fn records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(_, record)| serde_json::from_str(record).ok())
        .collect()
}

/// A journal's events, without their times, which differ from run to run.
fn events(path: &Path) -> Vec<Value> {
    records(path)
        .into_iter()
        .filter(|record| record["kind"] == "event")
        .map(|mut event| {
            event.as_object_mut().unwrap().remove("at_us");
            event
        })
        .collect()
}

fn finished(path: &Path) -> bool {
    records(path).iter().any(|record| record["kind"] == "end")
}

/// Lines, each ended as a journal ends them.
fn text_of(lines: &[&str]) -> String {
    lines.iter().flat_map(|line| [*line, "\n"]).collect()
}

/// What the run left in `out/`.
fn written(dir: &Path, count: usize) -> Vec<String> {
    (0..count)
        .map(|i| fs::read_to_string(dir.join(format!("out/{i}.txt"))).unwrap_or_default())
        .collect()
}

#[test]
fn a_durable_function_runs_only_in_a_durable_run() {
    let dir = sandbox("needs", 2);
    let mut args = vec!["--json", "run", "prog.wy"];
    args.extend(GRANTS);
    let refused: Value = serde_json::from_slice(&wyrd(&dir, &args).stdout).unwrap();
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(refused["refusals"][0]["code"], "W5001", "{refused}");
    assert_eq!(refused["refusals"][0]["repair"]["flag"], "--durable");
    assert!(!dir.join("out/0.txt").exists(), "nothing ran");

    let out = durably(&dir, "run.wyj");
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(stdout(&out).contains("main -> 16"), "{}", stdout(&out));
    let header = records(&dir.join("run.wyj"))
        .into_iter()
        .find(|record| record["kind"] == "run")
        .unwrap();
    assert_eq!(header["durable"], true);
    // Each act is intended before it is made: an intent, then its event.
    let kinds: Vec<(String, String)> = records(&dir.join("run.wyj"))
        .iter()
        .filter(|r| r["kind"] == "intent" || r["kind"] == "event")
        .map(|r| {
            (
                r["kind"].as_str().unwrap().to_string(),
                r["op"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    for (k, pair) in kinds.iter().enumerate() {
        if pair.1 == "fs.write" && pair.0 == "event" {
            assert_eq!(kinds[k - 1], ("intent".to_string(), "fs.write".to_string()));
        }
    }
    let verified = stdout(&wyrd(&dir, &["journal", "verify", "run.wyj"]));
    assert!(verified.contains("intact"), "{verified}");
}

#[test]
fn a_run_cut_anywhere_resumes_to_the_end_it_would_have_had() {
    // The whole run, then every way it could have been stopped: after each record, and
    // halfway through writing each line. Each is resumed, and each comes to the same end.
    let count = 3;
    let dir = sandbox("cut", count);
    assert!(durably(&dir, "whole.wyj").status.success());
    let whole = fs::read(dir.join("whole.wyj")).unwrap();
    let want = events(&dir.join("whole.wyj"));
    let (total, files) = expected(count);
    let lines: Vec<&[u8]> = whole
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    // The line the header is on: a cut that keeps less is of a run that had not begun.
    let header = lines
        .iter()
        .position(|line| String::from_utf8_lossy(line).contains("\"kind\":\"run\""))
        .unwrap();
    let mut cuts: Vec<(usize, String, Vec<u8>)> = Vec::new();
    for k in 1..lines.len() {
        let mut kept: Vec<u8> = lines[..k].join(&b'\n');
        kept.push(b'\n');
        let mut torn = kept.clone();
        torn.extend_from_slice(&lines[k][..lines[k].len() / 2]);
        cuts.push((k, format!("after line {k}"), kept));
        cuts.push((k, format!("torn in line {}", k + 1), torn));
    }
    let mut resumed = 0;
    for (kept, name, cut) in &cuts {
        for file in fs::read_dir(dir.join("out")).unwrap() {
            fs::remove_file(file.unwrap().path()).unwrap();
        }
        fs::write(dir.join("cut.wyj"), cut).unwrap();
        let out = wyrd(&dir, &["--json", "durable", "resume", "cut.wyj"]);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        if *kept <= header {
            // Cut before its header was whole: the run had not begun, and did nothing.
            assert_eq!(report["why"], "unstarted", "{name}: {report}");
            continue;
        }
        assert_eq!(report["status"], "ok", "{name}: {report}");
        assert_eq!(report["value"]["value"], total, "{name}: {report}");
        assert_eq!(events(&dir.join("cut.wyj")), want, "{name}");
        assert!(finished(&dir.join("cut.wyj")), "{name}");
        // What the cut-off run had already written, it wrote; the rest the resumed run
        // wrote. Here the directory was emptied, so the resumed run's writes are only
        // the live ones; what the record answered, it did not write again.
        let answered = report["durable"]["answered"].as_u64().unwrap();
        assert!(answered <= want.len() as u64, "{name}");
        resumed += 1;
    }
    assert!(resumed > cuts.len() / 2, "{resumed} of {}", cuts.len());
    // A cut that stopped before the end, resumed without the files it had written,
    // still finishes: the record answers for them.
    let _ = files;
}

/// A random number from a seed, the same for the same seed: kills land at different
/// places from run to run of the test only because the machine's speed differs.
fn next(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

/// Run the program durably in `dir`, and say when its journal first held a record and
/// when the run ended, in milliseconds from its start.
fn timed(dir: &Path) -> (u64, u64) {
    let journal = dir.join("run.wyj");
    let started = Instant::now();
    let mut child = Command::new(binary())
        .current_dir(dir)
        .args(["run", "prog.wy"])
        .args(GRANTS)
        .args(["--durable", "run.wyj"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut begun = None;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if begun.is_none() && fs::metadata(&journal).is_ok_and(|m| m.len() > 0) {
            begun = Some(started.elapsed());
        }
        std::thread::sleep(Duration::from_micros(250));
    };
    assert!(status.success(), "the reference run did not finish");
    let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX / 2);
    let span = ms(started.elapsed()).max(20);
    (ms(begun.unwrap_or_default()).min(span), span)
}

#[test]
fn a_durable_run_killed_at_random_resumes_to_the_same_end() {
    let count = 12;
    let (total, files) = expected(count);
    // When a whole run here has written its first record, and when it ends, to aim the
    // kills between the two: a kill before the journal begins finds a run that never
    // began, and one after the end kills nothing. A fast machine spends most of a run
    // starting up, so kills aimed at the whole of it can all miss the journaled part.
    // The fastest of three runs is the aim: a first run slowed by a cold start would
    // stretch it past where every later run has ended. Every round runs in the same
    // directory, so the paths it resolves are the same.
    let mut aim = (0, u64::MAX);
    let mut want = Vec::new();
    for _ in 0..3 {
        let reference = sandbox("killed", count);
        let (opens, span) = timed(&reference);
        if span < aim.1 {
            aim = (opens, span);
        }
        want = events(&reference.join("run.wyj"));
    }
    let (opens, span) = aim;

    let mut seed = 22;
    let mut killed_mid_run = 0;
    for round in 0..8 {
        let dir = sandbox("killed", count);
        let journal = dir.join("run.wyj");
        for attempt in 0..60 {
            let mut command = Command::new(binary());
            command
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // A run stopped before its header was written had not begun: it is run
            // again, as resuming it says to. Any other is resumed.
            let begun = records(&journal)
                .iter()
                .any(|record| record["kind"] == "run");
            if begun {
                command.args(["durable", "resume", "run.wyj"]);
            } else {
                command
                    .args(["run", "prog.wy"])
                    .args(GRANTS)
                    .args(["--durable", "run.wyj"]);
            }
            let mut child = command.spawn().unwrap();
            let delay = Duration::from_millis(opens + next(&mut seed) % (span - opens + 1));
            std::thread::sleep(delay);
            let ended = child.try_wait().unwrap().is_some();
            if !ended {
                child.kill().unwrap();
            }
            child.wait().unwrap();
            if journal.exists() && finished(&journal) {
                break;
            }
            if !ended && journal.exists() && fs::metadata(&journal).unwrap().len() > 0 {
                killed_mid_run += 1;
            }
            assert!(attempt < 59, "round {round} never finished");
        }
        assert_eq!(events(&journal), want, "round {round}");
        assert_eq!(written(&dir, count), files, "round {round}");
        let replayed = stdout(&wyrd(&dir, &["replay", "run.wyj"]));
        assert!(replayed.contains("the same"), "round {round}: {replayed}");
        let end = records(&journal)
            .into_iter()
            .find(|r| r["kind"] == "end")
            .unwrap();
        assert_eq!(end["value"]["value"], total, "round {round}");
    }
    println!("{killed_mid_run} kills landed while a run was going");
    assert!(killed_mid_run > 0, "no kill landed while a run was going");
}

#[test]
fn a_resumed_run_finishes_on_the_definitions_it_started_with() {
    let count = 3;
    let dir = sandbox("pinned", count);
    assert!(durably(&dir, "whole.wyj").status.success());
    let whole = fs::read_to_string(dir.join("whole.wyj")).unwrap();
    let lines: Vec<&str> = whole.lines().collect();
    // Stop it halfway through its records.
    let cut = text_of(&lines[..lines.len() / 2]);
    fs::write(dir.join("run.wyj"), cut).unwrap();
    // The file changes: it now triples what it reads.
    let source = fs::read_to_string(dir.join("prog.wy")).unwrap();
    fs::write(dir.join("prog.wy"), source.replace("n * 2", "n * 3")).unwrap();
    let out = wyrd(&dir, &["durable", "resume", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let (total, files) = expected(count);
    assert!(
        stdout(&out).contains(&format!("main -> {total}")),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        written(&dir, count),
        files,
        "the definitions it started with"
    );
    assert_eq!(events(&dir.join("run.wyj")), events(&dir.join("whole.wyj")));
    // The program it ran is the one it pinned, not the one the file now holds.
    let replayed = stdout(&wyrd(&dir, &["replay", "run.wyj"]));
    assert!(replayed.contains("the same"), "{replayed}");
    let against_file = stdout(&wyrd(&dir, &["replay", "run.wyj", "--program", "prog.wy"]));
    assert!(!against_file.contains("the same"), "{against_file}");
}

/// A stand-in that counts the requests it is sent.
fn serve() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let authority = listener.local_addr().unwrap().to_string();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(line) = request_line(&mut stream) else {
                continue;
            };
            log.lock().unwrap().push(line);
            let body = "{\"ok\":true}";
            let reply = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (authority, seen)
}

/// A request's first line, once all of it has arrived.
fn request_line(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..count]);
        let head_end = bytes.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if bytes.len() >= head_end + 4 + length {
            return head.lines().next().map(str::to_string);
        }
    }
}

#[test]
fn a_request_in_flight_is_sent_again_only_when_asked() {
    let (authority, seen) = serve();
    let dir = std::env::temp_dir().join(format!("wyrd-durable-doubt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(
        dir.join("post.wy"),
        format!(
            "module m\n\
             durable fn main(net: Net, fs: Fs) -> Str uses {{ io.net, io.fs.write }} {{\n    \
             let sent = match net.post(\"http://{authority}/orders\", \"one\") {{\n        \
             Ok(response) -> \"sent \" ++ response.status,\n        \
             Err(why) -> \"not sent: \" ++ why,\n    }}\n    \
             match fs.write(\"out/done.txt\", sent) {{\n        \
             Ok(done) -> sent,\n        \
             Err(why) -> why,\n    }}\n}}\n"
        ),
    )
    .unwrap();
    let grants = [
        "--grant".to_string(),
        format!("net={authority}"),
        "--grant".to_string(),
        "net.methods=POST".to_string(),
        "--grant".to_string(),
        "fs.write=out".to_string(),
    ];
    let mut args: Vec<&str> = vec!["run", "post.wy"];
    args.extend(grants.iter().map(String::as_str));
    args.extend(["--durable", "whole.wyj"]);
    let out = wyrd(&dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(seen.lock().unwrap().len(), 1);

    // Stopped with the request intended and not recorded as made: it may have arrived.
    let whole = fs::read_to_string(dir.join("whole.wyj")).unwrap();
    let lines: Vec<&str> = whole.lines().collect();
    let intent = lines
        .iter()
        .position(|line| line.contains("\"kind\":\"intent\"") && line.contains("\"op\":\"http\""))
        .expect("the request was intended first");
    let cut = text_of(&lines[..=intent]);
    fs::write(dir.join("run.wyj"), &cut).unwrap();
    let shown = stdout(&wyrd(&dir, &["journal", "show", "run.wyj"]));
    assert!(shown.contains("in flight when it stopped"), "{shown}");

    let refused: Value =
        serde_json::from_slice(&wyrd(&dir, &["--json", "durable", "resume", "run.wyj"]).stdout)
            .unwrap();
    assert_eq!(refused["status"], "not-resumed", "{refused}");
    assert_eq!(refused["code"], "W5002", "{refused}");
    assert_eq!(refused["repair"]["flag"], "--again", "{refused}");
    assert_eq!(seen.lock().unwrap().len(), 1, "nothing was sent");
    assert_eq!(
        fs::read_to_string(dir.join("run.wyj")).unwrap(),
        cut,
        "nothing was written"
    );

    let out = wyrd(&dir, &["durable", "resume", "run.wyj", "--again"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(stdout(&out).contains("made again"), "{}", stdout(&out));
    assert_eq!(seen.lock().unwrap().len(), 2, "sent again, once");
    assert!(finished(&dir.join("run.wyj")));
    let resumed = records(&dir.join("run.wyj"))
        .into_iter()
        .find(|r| r["kind"] == "resumed")
        .unwrap();
    assert!(
        resumed["again"]
            .as_str()
            .is_some_and(|again| again.contains("POST")),
        "{resumed}"
    );
}

#[test]
fn a_journal_that_cannot_be_resumed_says_why() {
    let dir = sandbox("why-not", 2);
    // A recording is not a durable run's journal.
    let mut args = vec!["run", "prog.wy"];
    args.extend(GRANTS);
    args.extend(["--durable", "durable.wyj"]);
    assert!(wyrd(&dir, &args).status.success());
    let plain = PROGRAM.replace("durable fn", "fn").replace("COUNT", "2");
    fs::write(dir.join("plain.wy"), plain).unwrap();
    let mut args = vec!["run", "plain.wy"];
    args.extend(GRANTS);
    args.extend(["--record", "recorded.wyj"]);
    assert!(wyrd(&dir, &args).status.success());
    let lines: Vec<String> = fs::read_to_string(dir.join("recorded.wyj"))
        .unwrap()
        .lines()
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(dir.join("recorded.wyj"), lines[..lines.len() - 2].concat()).unwrap();
    let why = |journal: &str, from: &Path| -> Value {
        let out = Command::new(binary())
            .current_dir(from)
            .args(["--json", "durable", "resume", journal])
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(why("recorded.wyj", &dir)["why"], "not-durable");
    // A finished run has nothing to resume, and nothing is wrong.
    let finished = Command::new(binary())
        .current_dir(&dir)
        .args(["durable", "resume", "durable.wyj"])
        .output()
        .unwrap();
    assert_eq!(finished.status.code(), Some(0));
    assert!(stdout(&finished).contains("nothing to resume"));
    // From another directory, its paths would lead elsewhere.
    let elsewhere = dir.join("out");
    let journal = dir.join("durable.wyj");
    let lines: Vec<String> = fs::read_to_string(&journal)
        .unwrap()
        .lines()
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(dir.join("stopped.wyj"), lines[..lines.len() - 3].concat()).unwrap();
    let report = why(dir.join("stopped.wyj").to_str().unwrap(), &elsewhere);
    assert_eq!(report["code"], "W5003", "{report}");
    assert!(report["repair"]["cd"].is_string(), "{report}");
}

/// The files a run left in `out/`, by name, with what each holds.
fn outputs(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn the_example_runs_only_durably_and_resumes_where_it_stopped() {
    // `examples/durable.wy`, run as its header says, on the run's own clock, so that its
    // waits take no time.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("wyrd-durable-example-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    for file in ["examples/durable.wy", "examples/data/numbers.txt"] {
        fs::copy(repo.join(file), dir.join(file)).unwrap();
    }
    let mut plain = vec!["run", "examples/durable.wy"];
    plain.extend([
        "--grant",
        "fs.read=examples/data",
        "--grant",
        "fs.write=out",
    ]);
    let refused = wyrd(&dir, &plain);
    assert_eq!(refused.status.code(), Some(1));
    assert!(stdout(&refused).contains("W5001"), "{}", stdout(&refused));
    let mut durable = plain.clone();
    durable.extend(["--durable", "whole.wyj"]);
    let whole = wyrd(&dir, &durable);
    assert!(
        stdout(&whole).contains("main -> Ok(7)"),
        "{}",
        stdout(&whole)
    );
    let all = outputs(&dir);
    assert_eq!(all.len(), 7, "a file for each number");

    // Stopped with its fourth write in flight, then resumed.
    let text = fs::read_to_string(dir.join("whole.wyj")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let fourth = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("\"kind\":\"intent\""))
        .nth(3)
        .map(|(at, _)| at)
        .expect("an intent before each write");
    fs::write(dir.join("run.wyj"), text_of(&lines[..=fourth])).unwrap();
    for file in fs::read_dir(dir.join("out")).unwrap() {
        fs::remove_file(file.unwrap().path()).unwrap();
    }
    let resumed = wyrd(&dir, &["durable", "resume", "run.wyj"]);
    assert!(
        stdout(&resumed).contains("main -> Ok(7)"),
        "{}",
        stdout(&resumed)
    );
    assert_eq!(events(&dir.join("run.wyj")), events(&dir.join("whole.wyj")));
    // What the stopped run had done was not done again. The write in flight was made
    // again, and the three after it were made for the first time.
    let numbers = fs::read_to_string(dir.join("examples/data/numbers.txt")).unwrap();
    let from_the_fourth: Vec<String> = numbers
        .split_whitespace()
        .skip(3)
        .map(|n| format!("collatz-{n}.txt"))
        .collect();
    let rest: Vec<(String, String)> = all
        .into_iter()
        .filter(|(name, _)| from_the_fourth.contains(name))
        .collect();
    assert_eq!(rest.len(), 4);
    assert_eq!(outputs(&dir), rest);
    let replayed = stdout(&wyrd(&dir, &["replay", "run.wyj"]));
    assert!(replayed.contains("the same"), "{replayed}");
}

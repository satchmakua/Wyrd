//! Recording a run, reading the record back, and replaying it with no world behind it.
//!
//! The world here is a few maps, so these test the journal itself: what a recording
//! holds, that every byte of it is covered by the chain, and that a replay answers from
//! the record and notices exactly where a run parts from it. The real filesystem and
//! network are recorded and replayed end to end in `wyrd-cli`'s tests.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use weft_journal::{
    describe, read, redact, run_config, shown, Clock, Definition, Divergence, Journal, Recorder,
    Recording, Redaction, Replay,
};
use wyrd_eval::{
    run_in_world, Grants, Host, HttpRequest, HttpResponse, Run, RunConfig, RuntimeError, Value,
};
use wyrd_syntax::{definition_hash, parse};

/// A world made of maps, rooted at `/work`.
#[derive(Default)]
struct FakeWorld {
    files: BTreeMap<String, String>,
    responses: BTreeMap<String, HttpResponse>,
    requests: usize,
    env: BTreeMap<String, String>,
    now: i64,
    slept: Vec<u64>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl FakeWorld {
    fn standard() -> Self {
        let mut world = FakeWorld::default();
        world
            .files
            .insert("/work/data/in.txt".to_string(), "hello".to_string());
        world.responses.insert(
            "http://api.example/v1".to_string(),
            HttpResponse {
                status: 200,
                headers: vec![("content-type".to_string(), "text/plain".to_string())],
                body: "fine".to_string(),
            },
        );
        world
            .env
            .insert("TOKEN".to_string(), "s3cret-token".to_string());
        world
    }
}

impl Host for FakeWorld {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(Path::new("/work"), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.files
            .get(&key(real))
            .cloned()
            .ok_or_else(|| "not found".to_string())
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.files.insert(key(real), text.to_string());
        Ok(())
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        let prefix = format!("{}/", key(real));
        Ok(self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix).map(str::to_string))
            .collect())
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.files.contains_key(&key(real))
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.requests += 1;
        self.responses
            .get(&request.url)
            .cloned()
            .ok_or_else(|| format!("no route to {}", request.url))
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }

    fn now_ms(&mut self) -> i64 {
        self.now
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.slept.push(ms);
        self.now += i64::try_from(ms).unwrap();
    }

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }
}

/// A program that does a little of everything: reads a file twice, makes a request
/// with a credential from the environment, writes a report, and prints.
const PROGRAM: &str = "module report
fn main(fs: Fs, net: Net) uses { io.fs.read, io.fs.write, io.net, io.print, env } {
    let text = fs.read(\"data/in.txt\").unwrap_or(\"?\")
    let again = fs.read(\"data/in.txt\").unwrap_or(\"?\")
    let token = env.get(\"TOKEN\").unwrap_or(\"none\")
    let headers = Map.from([[\"authorization\", \"Bearer \" ++ token]])
    match net.get(\"http://api.example/v1\", headers: headers) {
        Ok(response) -> io.print(\"status \" ++ response.status ++ \": \" ++ response.body),
        Err(why) -> io.print(\"no response: \" ++ why),
    }
    fs.write(\"out/report.txt\", text.upper() ++ again).is_ok()
}";

const GRANTS: &[&str] = &["fs.read=data", "fs.write=out", "net=api.example"];

fn config(src: &str, mut config: RunConfig) -> RunConfig {
    let parsed = parse(src);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "should check cleanly: {:#?}",
        checked.diagnostics
    );
    config.effect_bound = checked
        .effects_of("main")
        .map(|row| row.to_vec().into_iter().collect());
    config
}

fn recording(src: &str) -> Recording {
    let parsed = parse(src);
    Recording {
        wyrd: "test".to_string(),
        recorded_at_ms: 0,
        program_path: "report.wy".to_string(),
        source: src.to_string(),
        definitions: parsed
            .module
            .items
            .iter()
            .filter(|item| item.is_definition())
            .map(|item| Definition {
                kind: item.kind().to_string(),
                name: item.name().unwrap_or("_").to_string(),
                hash: definition_hash(item).to_hex(),
            })
            .collect(),
        entry: "main".to_string(),
        grants: GRANTS.iter().map(ToString::to_string).collect(),
        env: vec![("TOKEN".to_string(), None)],
        seed: 0,
        max_steps: 10_000_000,
        clock: Clock {
            real: false,
            start_ms: 0,
        },
        cwd: "/work".to_string(),
        principal: wyrd_eval::operator(),
        credentials: Vec::new(),
        process: None,
    }
}

/// Record `src` running in `world`, and return the journal's text and the outcome.
fn record(src: &str, world: &mut FakeWorld) -> (String, Result<Run, RuntimeError>) {
    let parsed = parse(src);
    let run_config = config(
        src,
        RunConfig {
            grants: Grants::parse(GRANTS).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    );
    let mut out = Vec::new();
    let mut recorder = Recorder::start(&mut *world, &mut out, recording(src)).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
    let (_, summary) = recorder.finish(&outcome).expect("finish");
    let text = String::from_utf8(out).expect("a journal is text");
    assert_eq!(
        summary.records + 1,
        text.lines().count(),
        "every record counted"
    );
    (text, outcome)
}

/// Replay `src` against a journal, with no world at all.
fn replay(journal: &Journal, src: &str) -> (Option<Divergence>, Result<Run, RuntimeError>) {
    let parsed = parse(src);
    let run_config = config(
        src,
        run_config(journal).expect("the recorded configuration"),
    );
    let mut host = Replay::new(journal);
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut host);
    (host.finish(&outcome), outcome)
}

#[test]
fn a_recording_holds_every_interaction_with_its_provenance() {
    let mut world = FakeWorld::standard();
    let (text, outcome) = record(PROGRAM, &mut world);
    assert_eq!(outcome.expect("the run succeeds").value, Value::bool(true));
    let journal = read(&text).expect("the journal reads back");

    let ops: Vec<&str> = journal.events.iter().map(|e| e.op.as_str()).collect();
    assert_eq!(
        ops,
        [
            "fs.resolve", // the granted `data`, where it really is
            "fs.resolve", // the granted `out`
            "fs.resolve", // data/in.txt
            "fs.read",
            "fs.resolve", // data/in.txt again
            "fs.read",
            "env",
            "http",
            "fs.resolve", // out/report.txt
            "fs.write",
        ]
    );
    let read = &journal.events[3];
    assert_eq!(read.provenance.operation, "Fs.read");
    assert_eq!(read.provenance.target, "data/in.txt");
    assert_eq!(
        read.provenance.authority,
        ["#0 `Fs` granted for data (read), out (write)"]
    );
    assert_eq!(journal.events[0].provenance.operation, "grant");
    assert_eq!(journal.events[0].provenance.target, "fs.read=data");
    let described = describe(read, &journal);
    assert!(described.starts_with("read "), "{described}");
    assert!(described.contains("in.txt → 5 bytes ("), "{described}");

    // The file's text was read twice and is stored once.
    let hellos = journal.blobs.values().filter(|b| b.text == "hello").count();
    assert_eq!(hellos, 1);

    let end = journal.end.as_ref().expect("the run finished recording");
    assert_eq!(end.status, "ok");
    assert_eq!(end.events, 10);
    assert_eq!(journal.output().unwrap(), ["status 200: fine"]);
    assert_eq!(journal.source(), Some(PROGRAM));
}

#[test]
fn every_byte_of_a_journal_is_covered_by_its_chain() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let bytes = text.as_bytes();
    // The line each byte is on, counting from 1; a line's ending belongs to it.
    let mut line_of = Vec::with_capacity(bytes.len());
    let mut line = 1;
    for &byte in bytes {
        line_of.push(line);
        if byte == b'\n' {
            line += 1;
        }
    }
    for (offset, &byte) in bytes.iter().enumerate() {
        let mut changed = bytes.to_vec();
        changed[offset] = byte ^ 0x01;
        let Ok(changed) = String::from_utf8(changed) else {
            continue; // not text any more: a file reader would refuse it before `read`
        };
        let broken = read(&changed).expect_err("a changed byte must be noticed");
        // The record named is the one on the changed byte's line: line 1 is the
        // format line, record 0.
        assert_eq!(
            broken.record,
            line_of[offset] - 1,
            "byte {offset} ({:?}) on line {}: {broken}",
            byte as char,
            line_of[offset]
        );
    }
}

#[test]
fn the_shapes_of_a_broken_journal_are_named() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let reason = |text: &str| read(text).expect_err("broken").to_string();

    assert!(reason("not a journal\n").contains("not a wyrd journal"));
    assert!(reason("wyrd.journal.v9\n").contains("does not read"));

    // Records dropped from the middle: the next one no longer follows its link.
    let mut lines: Vec<&str> = text.lines().collect();
    lines.remove(5);
    let shortened = lines.join("\n");
    assert!(reason(&shortened).starts_with("record 5 (line 6): does not match its link"));

    // Records swapped: the same.
    let mut lines: Vec<&str> = text.lines().collect();
    lines.swap(4, 5);
    assert!(reason(&lines.join("\n")).starts_with("record 4 (line 5)"));
}

#[test]
fn a_journal_cut_short_verifies_as_far_as_it_goes() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    // A run that died part-way: everything up to some record, and no end.
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines[..lines.len() - 3].join("\n") + "\n";
    let journal = read(&cut).expect("a prefix is a valid journal");
    assert!(journal.end.is_none());
    assert!(!journal.events.is_empty());
}

#[test]
fn a_replay_answers_from_the_record_with_no_world_behind_it() {
    let (text, recorded) = record(PROGRAM, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();
    let (divergence, replayed) = replay(&journal, PROGRAM);
    assert_eq!(divergence, None, "a faithful replay parts from nothing");
    let (recorded, replayed) = (recorded.unwrap(), replayed.unwrap());
    assert_eq!(recorded.value, replayed.value);
    assert_eq!(recorded.output, replayed.output);
}

#[test]
fn a_changed_program_diverges_at_its_first_different_interaction() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();

    // The report is written differently: the same interactions until the write.
    let edited = PROGRAM.replace("text.upper() ++ again", "text ++ again");
    let (divergence, _) = replay(&journal, &edited);
    let divergence = divergence.expect("the write differs");
    assert_eq!(divergence.at, "event 9");
    assert!(
        divergence.recorded.starts_with("write 10 bytes"),
        "{divergence:?}"
    );
    assert!(
        divergence.replayed.starts_with("write 10 bytes to"),
        "{divergence:?}"
    );

    // A different file: the very first read differs.
    let edited = PROGRAM.replacen("data/in.txt", "data/other.txt", 1);
    let (divergence, _) = replay(&journal, &edited);
    let divergence = divergence.expect("the path differs");
    assert_eq!(divergence.at, "event 2");
    assert!(
        divergence.recorded.contains("resolve `data/in.txt`"),
        "{divergence:?}"
    );
    assert!(
        divergence.replayed.contains("resolve `data/other.txt`"),
        "{divergence:?}"
    );
}

#[test]
fn a_run_that_does_less_or_more_than_its_record_diverges() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();

    let less = PROGRAM.replace(
        "    fs.write(\"out/report.txt\", text.upper() ++ again).is_ok()\n",
        "    true\n",
    );
    let (divergence, _) = replay(&journal, &less);
    let divergence = divergence.expect("it stops short");
    assert_eq!(divergence.at, "event 8");
    assert_eq!(
        divergence.replayed,
        "nothing: this run made no more interactions"
    );

    // (Reading `data` was granted; reading `out` was not, and the broker would refuse
    // that before any interaction.)
    let more = PROGRAM.replace(
        "    fs.write(\"out/report.txt\", text.upper() ++ again).is_ok()\n",
        "    fs.write(\"out/report.txt\", text.upper() ++ again).is_ok()\n    fs.exists(\"data/in.txt\")\n",
    );
    let (divergence, outcome) = replay(&journal, &more);
    let divergence = divergence.expect("it goes further");
    assert_eq!(divergence.at, "event 10");
    assert!(
        divergence.recorded.starts_with("nothing more"),
        "{divergence:?}"
    );
    assert!(
        outcome
            .expect_err("the replay stops the run")
            .to_string()
            .contains("diverged"),
        "a diverged replay does not run on"
    );
}

#[test]
fn different_output_or_a_different_result_is_a_divergence() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();
    let louder = PROGRAM.replace("\"status \"", "\"STATUS \"");
    let (divergence, _) = replay(&journal, &louder);
    assert_eq!(
        divergence.expect("the output differs"),
        Divergence {
            at: "output line 1".to_string(),
            recorded: "`status 200: fine`".to_string(),
            replayed: "`STATUS 200: fine`".to_string(),
        }
    );

    let negated = PROGRAM.replace(".is_ok()\n}", ".is_err()\n}");
    let (divergence, _) = replay(&journal, &negated);
    let divergence = divergence.expect("the result differs");
    assert_eq!(divergence.at, "the result");
}

#[test]
fn secrets_are_kept_for_replay_and_never_shown() {
    let (text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();
    // The token reached the run twice: read from the environment, sent in a header.
    // Both are in the journal, because replay answers with them...
    let secret_blobs: Vec<_> = journal.blobs.values().filter(|b| b.secret).collect();
    assert!(secret_blobs.iter().any(|b| b.text == "s3cret-token"));
    assert!(secret_blobs
        .iter()
        .any(|b| b.text.contains("Bearer s3cret-token")));
    // ...and neither they nor their hashes appear in anything `show` prints.
    let secret_hashes: Vec<&str> = secret_blobs.iter().map(|b| b.hash.as_str()).collect();
    for event in &journal.events {
        let printed = format!("{}\n{}", describe(event, &journal), shown(event, &journal));
        assert!(!printed.contains("s3cret"), "{printed}");
        for hash in &secret_hashes {
            assert!(!printed.contains(hash), "a secret's hash leaked: {printed}");
        }
    }
}

#[test]
fn a_recording_that_cannot_be_written_stops_the_run() {
    /// A file that takes the header and nothing after it.
    struct Full {
        room: usize,
    }
    impl std::io::Write for Full {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.room < bytes.len() {
                return Err(std::io::Error::other("no space left"));
            }
            self.room -= bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // Room for everything up to the first file read's event, and not one record more.
    let (full_text, _) = record(PROGRAM, &mut FakeWorld::standard());
    let first_read = full_text.find("\"op\":\"fs.read\"").expect("a read event");
    let room = first_read + full_text[first_read..].find('\n').expect("its line ends") + 1;

    let parsed = parse(PROGRAM);
    let mut world = FakeWorld::standard();
    let run_config = config(
        PROGRAM,
        RunConfig {
            grants: Grants::parse(GRANTS).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    );
    let mut recorder =
        Recorder::start(&mut world, Full { room }, recording(PROGRAM)).expect("the header fits");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
    let err = outcome.expect_err("an unrecorded run does not go on");
    assert!(
        err.to_string().contains("journal could not be written"),
        "{err}"
    );
    assert!(recorder.finish(&Err(err)).is_err());
    // An interaction is recorded after it happens, so the one whose record failed is
    // the last the run makes: here, resolving the file a second time. Nothing after.
    assert_eq!(world.requests, 0, "it stopped before reaching the network");
    assert!(
        !world.files.contains_key("/work/out/report.txt"),
        "nor wrote the report"
    );
}

#[test]
fn a_real_wait_is_recorded_and_not_waited_again_on_replay() {
    let src = "module nap\nfn main() -> Int uses { clock } {\n    let before = clock.now()\n    clock.sleep(25)\n    clock.now() - before\n}";
    let parsed = parse(src);
    let mut world = FakeWorld {
        now: 1_000,
        ..FakeWorld::default()
    };
    let run_config = config(
        src,
        RunConfig {
            real_clock: true,
            ..RunConfig::default()
        },
    );
    let mut header = recording(src);
    header.grants = Vec::new();
    header.env = Vec::new();
    header.clock = Clock {
        real: true,
        start_ms: 0,
    };
    let mut out = Vec::new();
    let mut recorder = Recorder::start(&mut world, &mut out, header).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
    recorder.finish(&outcome).expect("finish");
    assert_eq!(outcome.expect("runs").value, Value::int(25));
    assert_eq!(world.slept, vec![25]);

    let journal = read(&String::from_utf8(out).unwrap()).unwrap();
    let wait = journal
        .events
        .iter()
        .find(|event| event.op == "sleep")
        .expect("the wait is an event");
    assert_eq!(wait.args, serde_json::json!({ "ms": 25 }));
    assert_eq!(describe(wait, &journal), "wait 25 ms → waited");

    // Replayed with no world at all: the same answer, and nothing waits.
    let (divergence, replayed) = replay(&journal, src);
    assert_eq!(divergence, None);
    assert_eq!(replayed.expect("replays").value, Value::int(25));
    // A program that waits a different time is not the run that was recorded.
    let (divergence, _) = replay(&journal, &src.replace("25", "40"));
    assert!(divergence.is_some(), "a different wait diverges");
}

#[test]
fn a_redacted_journal_names_its_recording_and_replays_as_it_does() {
    // A server that names the account in its answer, as some do.
    let mut world = FakeWorld::standard();
    world
        .responses
        .get_mut("http://api.example/v1")
        .expect("the standard response")
        .headers
        .push(("X-Org-Id".to_string(), "org-7731".to_string()));
    let (text, recorded) = record(PROGRAM, &mut world);
    assert!(
        text.contains("org-7731"),
        "the recording keeps what was sent"
    );
    let journal = read(&text).unwrap();

    let mut out = Vec::new();
    let done = redact(&journal, &["x-org-id".to_string()], &mut out).expect("redacted");
    assert_eq!((done.responses, done.headers), (1, 1));
    assert_eq!(done.from_head, journal.head);
    let copy_text = String::from_utf8(out).unwrap();
    assert!(
        !copy_text.contains("org-7731"),
        "the copy holds no trace of it"
    );

    // The copy is a journal of its own: it verifies, has its own head, and names the
    // recording it came from.
    let copy = read(&copy_text).expect("the copy verifies");
    assert_eq!(copy.head, done.head);
    assert_ne!(copy.head, journal.head);
    assert_eq!(
        copy.header.redacted,
        Some(Redaction {
            from_head: journal.head.clone(),
            dropped_response_headers: vec!["x-org-id".to_string()],
        })
    );
    assert_eq!(copy.events.len(), journal.events.len());

    // And it replays as the recording does.
    let (divergence, replayed) = replay(&copy, PROGRAM);
    assert_eq!(divergence, None);
    let (recorded, replayed) = (recorded.unwrap(), replayed.unwrap());
    assert_eq!(recorded.value, replayed.value);
    assert_eq!(recorded.output, replayed.output);

    // Redacted again, it still names the recording, and the list grows.
    let mut again = Vec::new();
    let twice = redact(&copy, &["X-Other".to_string()], &mut again).expect("redacted again");
    assert_eq!(twice.from_head, journal.head);
    assert_eq!(twice.dropped, vec!["x-org-id", "x-other"]);
    assert_eq!(twice.responses, 0);
    assert!(read(&String::from_utf8(again).unwrap()).is_ok());
}

#[test]
fn a_tool_call_is_recorded_and_answered_on_replay_without_running() {
    let mut world = FakeWorld::default();
    let mut out = Vec::new();
    let mut recorder = Recorder::start(&mut world, &mut out, recording(PROGRAM)).expect("start");
    let mut ran = 0;
    let answer = recorder.tool("summarize", "{\"words\":3}", &mut || {
        ran += 1;
        Ok("three words".to_string())
    });
    assert_eq!(answer, Ok("three words".to_string()));
    let failed = recorder.tool("lookup", "{}", &mut || Err("no such entry".to_string()));
    assert_eq!(failed, Err("no such entry".to_string()));
    let ended: Result<Run, RuntimeError> = Ok(Run {
        value: Value::Unit,
        output: Vec::new(),
        performances: 2,
    });
    recorder.finish(&ended).expect("finish");
    assert_eq!(ran, 1, "the tool ran once, when it was recorded");

    let journal = read(&String::from_utf8(out).unwrap()).unwrap();
    let calls: Vec<_> = journal.events.iter().filter(|e| e.op == "tool").collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].args["name"], "summarize");
    assert!(describe(calls[0], &journal).starts_with("call the tool `summarize`"));

    // Replayed, each call is answered from the record, and nothing runs.
    let mut replay = Replay::new(&journal);
    let mut never = || -> Result<String, String> { panic!("a replay runs no tool") };
    assert_eq!(
        replay.tool("summarize", "{\"words\":3}", &mut never),
        Ok("three words".to_string())
    );
    assert_eq!(
        replay.tool("lookup", "{}", &mut never),
        Err("no such entry".to_string())
    );
    assert_eq!(
        replay.finish(&ended),
        None,
        "a faithful replay parts from nothing"
    );

    // A call with other arguments is not the call that was recorded.
    let mut replay = Replay::new(&journal);
    let answer = replay.tool("summarize", "{\"words\":4}", &mut never);
    assert!(answer.is_err());
    assert!(
        replay.halted().is_some(),
        "the replay stops at the call that differs"
    );
}

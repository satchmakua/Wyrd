//! Recording a run, reading the record back, and replaying it with no world behind it.
//!
//! The world here is a few maps, so these test the journal itself: what a recording
//! holds, that every byte of it is covered by the chain, and that a replay answers from
//! the record and notices exactly where a run parts from it. The real filesystem and
//! network are recorded and replayed end to end in `wyrd-cli`'s tests.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use weft_journal::{
    describe, is_act, read, read_tail, redact, run_config, shown, Clock, Definition, Divergence,
    Event, Execute, Executed, Journal, Preview, Record, Recorder, Recording, Redaction, Replay,
    Resume, Resumed, Writer,
};
use wyrd_eval::{
    run_in_world, Declassification, Grants, Host, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, Provenance, Run, RunConfig, RuntimeError, Value,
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
    /// What the model service answers, in order. With none left, it is down.
    answers: VecDeque<Result<ModelAnswer, String>>,
    /// Every model call made, in order.
    calls: Vec<ModelCall>,
    /// Every request made, in order: its method, its URL, and what it sent.
    sent: Vec<(String, String, Option<String>)>,
    /// Every file written, in order.
    wrote: Vec<String>,
    /// Where a ledger's bytes arrive, if a test watches them, and what had arrived
    /// there when each file was written (M28).
    probe: Option<Arc<Mutex<Vec<u8>>>>,
    seen_at_write: Vec<String>,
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
        if let Some(probe) = &self.probe {
            let arrived = String::from_utf8_lossy(&probe.lock().unwrap()).into_owned();
            self.seen_at_write.push(arrived);
        }
        self.wrote.push(key(real));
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
        self.sent.push((
            request.method.to_string(),
            request.url.clone(),
            request.body.clone(),
        ));
        self.responses
            .get(&request.url)
            .cloned()
            .ok_or_else(|| format!("no route to {}", request.url))
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        self.calls.push(call.clone());
        self.answers
            .pop_front()
            .unwrap_or_else(|| Err("the model service is down".to_string()))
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

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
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
    recording_under(src, GRANTS)
}

fn recording_under(src: &str, grants: &[&str]) -> Recording {
    let parsed = parse(src);
    Recording {
        policies: Vec::new(),
        labels: Vec::new(),
        clearances: Vec::new(),
        durable: false,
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
        grants: grants.iter().map(ToString::to_string).collect(),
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
    record_under(src, world, GRANTS)
}

/// Record `src` running in `world` under `grants`.
fn record_under(
    src: &str,
    world: &mut FakeWorld,
    grants: &[&str],
) -> (String, Result<Run, RuntimeError>) {
    let parsed = parse(src);
    let run_config = config(
        src,
        RunConfig {
            grants: Grants::parse(grants).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    );
    let mut out = Vec::new();
    let mut recorder =
        Recorder::start(&mut *world, &mut out, recording_under(src, grants)).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
    let (_, summary) = recorder.finish(&outcome).expect("finish");
    let text = String::from_utf8(out).expect("a journal is text");
    assert_eq!(
        summary.records + 1,
        text.lines().count(),
        "every record counted"
    );
    // What the journal cost is counted, and is part of what the run took.
    assert!(summary.journal_us > 0, "{summary:?}");
    assert!(summary.journal_us <= summary.run_us + 1_000, "{summary:?}");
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
        native: wyrd_eval::NativeStats::default(),
        actors: wyrd_eval::ActorStats::default(),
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

/// A program that reads an issue, asks a model to label it within a budget, and writes
/// the label down.
const TRIAGE: &str = "module triage
fn main(model: Model, fs: Fs) -> Result uses { io.model, io.fs.read, io.fs.write } {
    let issue = fs.read(\"data/in.txt\")?
    let cheap = model.metered(tokens: 2000, usd: 0.01)
    let label = cheap.complete(\"Label this issue in one word: \" ++ issue, system: \"You label issues.\", max_tokens: 16)?
    fs.write(\"out/label.txt\", label)
}";

const MODEL_GRANTS: &[&str] = &[
    "fs.read=data",
    "fs.write=out",
    "model=anthropic/claude-haiku-5-5",
    "model.price=anthropic/claude-haiku-5-5=1:5",
    "model.endpoint=anthropic=http://127.0.0.1:9/v1/messages",
];

#[test]
fn a_model_call_is_recorded_with_what_it_used_and_answered_from_the_record() {
    let mut world = FakeWorld::standard();
    world.answers.push_back(Ok(ModelAnswer {
        text: "bug".to_string(),
        input_tokens: 31,
        output_tokens: 2,
        stop: "end".to_string(),
    }));
    let (text, recorded) = record_under(TRIAGE, &mut world, MODEL_GRANTS);
    let recorded = recorded.expect("the run succeeds");
    assert_eq!(world.calls.len(), 1);
    assert_eq!(world.files["/work/out/label.txt"], "bug");
    let journal = read(&text).expect("the journal reads back");
    let calls: Vec<_> = journal.events.iter().filter(|e| e.op == "model").collect();
    assert_eq!(calls.len(), 1);
    let call = calls[0];

    // What was asked: which model, where, and the prompt and what framed it, as
    // payloads.
    let blob = |hash: &serde_json::Value| {
        journal
            .text(hash.as_str().expect("a hash"))
            .expect("the payload is in the journal")
            .to_string()
    };
    assert_eq!(call.args["provider"], "anthropic");
    assert_eq!(call.args["model"], "claude-haiku-5-5");
    assert_eq!(call.args["endpoint"], "http://127.0.0.1:9/v1/messages");
    assert_eq!(call.args["max_tokens"], 16);
    assert_eq!(call.args["price"], serde_json::json!([1_000, 5_000]));
    assert_eq!(
        blob(&call.args["prompt"]),
        "Label this issue in one word: hello"
    );
    assert_eq!(blob(&call.args["system"]), "You label issues.");
    // What came back, what it used, and what that cost at the operator's price.
    let answer = &call.result["ok"];
    assert_eq!(blob(&answer["text"]), "bug");
    assert_eq!(answer["input_tokens"], 31);
    assert_eq!(answer["output_tokens"], 2);
    assert_eq!(answer["stop"], "end");
    assert_eq!(answer["cost_nanodollars"], 31 * 1_000 + 2 * 5_000);
    // And under what authority: the grant, and the budget the program set on it.
    assert_eq!(call.provenance.operation, "Model.complete");
    assert_eq!(call.provenance.target, "anthropic/claude-haiku-5-5");
    assert_eq!(
        call.provenance.authority,
        [
            "#0 `Model` granted for anthropic/claude-haiku-5-5",
            "#2 metered to 2000 tokens, $0.010000",
        ]
    );
    let described = describe(call, &journal);
    assert!(
        described.starts_with("ask anthropic/claude-haiku-5-5 with 35 bytes ("),
        "{described}"
    );
    assert!(
        described.ends_with("), 31 input and 2 output tokens, $0.000041"),
        "{described}"
    );
    let as_shown = shown(call, &journal);
    assert_eq!(as_shown["args"]["prompt"]["bytes"], 35);
    assert_eq!(as_shown["result"]["ok"]["text"]["bytes"], 3);
    assert_eq!(as_shown["result"]["ok"]["output_tokens"], 2);

    // Replayed, the answer comes from the record: there is no model to ask.
    let (divergence, replayed) = replay(&journal, TRIAGE);
    assert_eq!(divergence, None, "a faithful replay parts from nothing");
    assert_eq!(replayed.expect("replays").value, recorded.value);

    // Another prompt is another call, and so is the same call under another budget.
    let edited = TRIAGE.replace("in one word", "in two words");
    let (divergence, _) = replay(&journal, &edited);
    let divergence = divergence.expect("the prompt differs");
    assert_eq!(divergence.at, format!("event {}", call.index));
    assert!(
        divergence.recorded.contains("with 35 bytes"),
        "{divergence:?}"
    );
    assert!(
        divergence.replayed.contains("with 36 bytes"),
        "{divergence:?}"
    );
    let edited = TRIAGE.replace("tokens: 2000", "tokens: 3000");
    let (divergence, _) = replay(&journal, &edited);
    assert_eq!(
        divergence.expect("the authority differs").at,
        format!("event {}", call.index)
    );
}

#[test]
fn a_model_call_that_failed_or_was_refused_is_on_the_record_too() {
    // The service is down: the failure is what the model call's record holds, and a
    // replay fails the same way.
    let mut down = FakeWorld::standard();
    let (text, recorded) = record_under(TRIAGE, &mut down, MODEL_GRANTS);
    let journal = read(&text).unwrap();
    let failed = journal
        .events
        .iter()
        .find(|e| e.op == "model")
        .expect("the call was made");
    assert_eq!(failed.result["err"], "the model service is down");
    assert!(
        describe(failed, &journal).ends_with("→ failed: the model service is down"),
        "{}",
        describe(failed, &journal)
    );
    let (divergence, replayed) = replay(&journal, TRIAGE);
    assert_eq!(divergence, None);
    assert_eq!(replayed.unwrap().value, recorded.unwrap().value);

    // A call its budget does not cover is never made, so there is no interaction to
    // record: the run's end says why it stopped.
    let tight = TRIAGE.replace("tokens: 2000", "tokens: 20");
    let mut world = FakeWorld::standard();
    let (text, stopped) = record_under(&tight, &mut world, MODEL_GRANTS);
    assert!(stopped.is_err());
    assert!(world.calls.is_empty());
    let journal = read(&text).unwrap();
    assert!(journal.events.iter().all(|e| e.op != "model"));
    let end = journal.end.as_ref().expect("the run's end is recorded");
    assert_eq!(end.status, "error");
    let why = end.error.as_deref().unwrap_or_default();
    assert!(why.contains("20 tokens left of its budget"), "{why}");
    let (divergence, _) = replay(&journal, &tight);
    assert_eq!(divergence, None, "a refusal replays as a refusal");
}

// --- Preview and execute ---------------------------------------------------------------

/// A program that looks before it acts: it reads a file and a page, posts what it
/// found, writes a report, and reads its own report back.
const ACTING: &str = "module acting
fn main(fs: Fs, net: Net) -> Result uses { io.fs.read, io.fs.write, io.net, io.print } {
    let text = fs.read(\"data/in.txt\")?
    let seen = net.get(\"http://api.example/v1\")?
    let sent = net.post(\"http://api.example/v1\", text ++ \":\" ++ seen.body)?
    io.print(\"posted: \" ++ sent.status)
    fs.write(\"out/report.txt\", text.upper())?
    let back = fs.read(\"out/report.txt\")?
    io.print(\"wrote: \" ++ back)
    Ok(sent.status)
}";

/// What the acting program runs under: it reads its data, reads and writes its output,
/// and reaches one host.
const ACTING_GRANTS: &[&str] = &["fs.read=data", "fs=out", "net=api.example"];

/// Preview `src` in `world`, and return the preview's journal and how the run went.
fn preview(src: &str, world: &mut FakeWorld) -> (String, Result<Run, RuntimeError>) {
    let parsed = parse(src);
    let run_config = config(
        src,
        RunConfig {
            grants: Grants::parse(ACTING_GRANTS).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    );
    let mut out = Vec::new();
    let mut previewer =
        Preview::start(&mut *world, &mut out, recording_under(src, ACTING_GRANTS)).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut previewer);
    previewer.finish(&outcome).expect("finish");
    (String::from_utf8(out).expect("a journal is text"), outcome)
}

/// Execute `src` against a preview's journal, in `world`.
fn execute(
    journal: &Journal,
    src: &str,
    world: &mut FakeWorld,
) -> (Executed, Result<Run, RuntimeError>) {
    let parsed = parse(src);
    let run_config = config(
        src,
        run_config(journal).expect("the previewed configuration"),
    );
    let mut host = Execute::new(journal, &mut *world).expect("a preview");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut host);
    let (_, executed) = host.finish(&outcome);
    (executed, outcome)
}

/// The world a preview was made in, changed since: another file, another page, and a
/// service that answers a POST with 201.
fn changed() -> FakeWorld {
    let mut world = FakeWorld::standard();
    world
        .files
        .insert("/work/data/in.txt".to_string(), "changed".to_string());
    let page = world.responses.get_mut("http://api.example/v1").unwrap();
    page.status = 201;
    page.body = "different".to_string();
    world
}

#[test]
fn a_preview_observes_for_real_and_records_its_acts_without_performing_them() {
    let mut world = FakeWorld::standard();
    let (text, outcome) = preview(ACTING, &mut world);
    let run = outcome.expect("the previewed run finishes");
    // Each act was taken to have succeeded, and the report the preview "wrote" read
    // back as what was written.
    assert_eq!(run.output, ["posted: 200", "wrote: HELLO"]);

    // Nothing was written and nothing but the GET was sent.
    assert!(world.wrote.is_empty(), "{:?}", world.wrote);
    assert!(!world.files.contains_key("/work/out/report.txt"));
    assert_eq!(world.sent.len(), 1);
    assert_eq!(world.sent[0].0, "GET");

    // The journal says it is a preview, and which interactions were not made.
    let journal = read(&text).expect("the preview's chain is intact");
    assert!(journal.header.preview);
    let acts: Vec<_> = journal.events.iter().filter(|e| is_act(e)).collect();
    assert_eq!(acts.len(), 2);
    assert!(acts.iter().all(|act| act.previewed));
    let would_post = describe(acts[0], &journal);
    assert!(
        would_post.starts_with("would POST http://api.example/v1 with 10 bytes ("),
        "{would_post}"
    );
    let would_write = describe(acts[1], &journal);
    assert!(
        would_write.starts_with("would write 5 bytes ("),
        "{would_write}"
    );
    assert!(would_write.ends_with("report.txt"), "{would_write}");
    // What was observed was observed: those events are as a recording's.
    let observed: Vec<_> = journal
        .events
        .iter()
        .filter(|e| !e.previewed)
        .map(|e| e.op.as_str())
        .collect();
    assert_eq!(
        observed,
        [
            "fs.resolve",
            "fs.resolve",
            "fs.resolve",
            "fs.read",
            "http",
            "fs.resolve",
            "fs.resolve"
        ]
    );
    let read_back = journal.events.last().expect("the read of the report");
    assert_eq!(read_back.op, "fs.read");
    assert!(read_back.previewed);
    assert!(describe(read_back, &journal).ends_with(", as previewed"));

    // A recording of the same run says nothing of previews: its bytes are as before.
    let (recorded, _) = record_under(ACTING, &mut FakeWorld::standard(), ACTING_GRANTS);
    assert!(
        !recorded.contains("preview"),
        "a recording carries no trace of previews"
    );
    assert!(!read(&recorded).unwrap().header.preview);

    // A preview replays offline like any journal, to the same output.
    let (divergence, replayed) = replay(&journal, ACTING);
    assert_eq!(divergence, None);
    assert_eq!(replayed.unwrap().output, run.output);
}

#[test]
fn an_execution_does_exactly_the_acts_previewed_from_what_the_preview_saw() {
    let (text, _) = preview(ACTING, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();

    // The world has changed since. The run sees what the preview saw, so it does what
    // the preview said it would: the same post, the same report.
    let mut world = changed();
    let (executed, outcome) = execute(&journal, ACTING, &mut world);
    assert_eq!(
        executed,
        Executed {
            performed: 2,
            previewed: 2,
            stopped: None,
        }
    );
    assert!(executed.complete());
    assert_eq!(
        world.sent,
        [(
            "POST".to_string(),
            "http://api.example/v1".to_string(),
            Some("hello:fine".to_string())
        )],
        "only the act was sent, with what the preview saw"
    );
    assert_eq!(world.wrote, ["/work/out/report.txt"]);
    assert_eq!(world.files["/work/out/report.txt"], "HELLO");
    // What an act really answered is what the program is told: the service said 201,
    // where the preview assumed 200. That is not a parting from the preview.
    let run = outcome.expect("the run finishes");
    assert_eq!(run.output, ["posted: 201", "wrote: HELLO"]);
}

#[test]
fn an_edited_program_is_stopped_before_its_first_act_that_was_not_previewed() {
    let (text, _) = preview(ACTING, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();

    // It would post something else: stopped before the post. Nothing is sent or written.
    let edited = ACTING.replace("text ++ \":\" ++ seen.body", "text ++ \"!\"");
    let mut world = changed();
    let (executed, outcome) = execute(&journal, &edited, &mut world);
    assert_eq!((executed.performed, executed.previewed), (0, 2));
    let stopped = executed.stopped.expect("it parted from the preview");
    assert!(
        stopped
            .recorded
            .starts_with("would POST http://api.example/v1"),
        "{stopped:?}"
    );
    assert!(
        stopped.replayed.starts_with("POST http://api.example/v1"),
        "{stopped:?}"
    );
    assert!(world.sent.is_empty() && world.wrote.is_empty());
    assert!(outcome.is_err(), "the run was stopped");

    // It would write something else: the post, which was previewed, is made, and the
    // run is stopped before the write.
    let edited = ACTING.replace("text.upper()", "text");
    let mut world = changed();
    let (executed, _) = execute(&journal, &edited, &mut world);
    assert_eq!((executed.performed, executed.previewed), (1, 2));
    assert!(executed.stopped.is_some() && !executed.complete());
    assert_eq!(world.sent.len(), 1);
    assert!(
        world.wrote.is_empty(),
        "the write was not previewed, so it was not made"
    );

    // It would look at something the preview never looked at: stopped at the look.
    let edited = ACTING.replace("data/in.txt", "data/other.txt");
    let mut world = changed();
    let (executed, _) = execute(&journal, &edited, &mut world);
    assert_eq!(executed.performed, 0);
    assert!(world.sent.is_empty() && world.wrote.is_empty());

    // And an act more than the preview had is not made.
    let more = ACTING.replace(
        "    Ok(sent.status)",
        "    fs.write(\"out/extra.txt\", \"more\")?\n    Ok(sent.status)",
    );
    let mut world = changed();
    let (executed, _) = execute(&journal, &more, &mut world);
    assert_eq!((executed.performed, executed.previewed), (2, 2));
    assert!(executed.stopped.is_some());
    assert_eq!(
        world.wrote,
        ["/work/out/report.txt"],
        "the extra write was not made"
    );
}

#[test]
fn an_act_that_fails_ends_the_run_short_of_its_preview() {
    let (text, _) = preview(ACTING, &mut FakeWorld::standard());
    let journal = read(&text).unwrap();
    // The service is gone: the post is tried and fails, the program stops at `?`, and
    // the write that followed in the preview is not made.
    let mut world = FakeWorld::standard();
    world.responses.clear();
    let (executed, outcome) = execute(&journal, ACTING, &mut world);
    assert_eq!((executed.performed, executed.previewed), (1, 2));
    let stopped = executed.stopped.expect("the run ended short");
    // What the preview recorded next was the write's first step: where its path leads.
    assert!(
        stopped.recorded.contains("for Fs.write `out/report.txt`"),
        "{stopped:?}"
    );
    assert_eq!(
        stopped.replayed,
        "nothing: this run made no more interactions"
    );
    assert!(world.wrote.is_empty());
    assert!(
        outcome.is_ok(),
        "the program returned the failure as a value"
    );
}

#[test]
fn only_a_preview_that_finished_can_be_executed() {
    // A recording is of acts already made.
    let (recorded, _) = record_under(ACTING, &mut FakeWorld::standard(), ACTING_GRANTS);
    let journal = read(&recorded).unwrap();
    let refused = Execute::new(&journal, FakeWorld::default())
        .err()
        .expect("not a preview");
    assert!(refused.contains("not a preview"), "{refused}");

    // A preview of a run that was refused says nothing about what it would have done.
    let reaching = ACTING.replace("out/report.txt", "elsewhere/report.txt");
    let (text, outcome) = preview(&reaching, &mut FakeWorld::standard());
    assert!(outcome.is_err(), "the write is outside the grant");
    let journal = read(&text).unwrap();
    let refused = Execute::new(&journal, FakeWorld::default())
        .err()
        .expect("it did not finish");
    assert!(refused.contains("did not finish"), "{refused}");
}

// --- Durable journals (M22) -----------------------------------------------------------

/// `PROGRAM`, recorded durably in a standard world: the journal's text.
fn record_durably() -> String {
    let parsed = parse(PROGRAM);
    let run_config = config(
        PROGRAM,
        RunConfig {
            grants: Grants::parse(GRANTS).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    );
    let mut world = FakeWorld::standard();
    let mut out = Vec::new();
    let mut recording = recording(PROGRAM);
    recording.durable = true;
    let mut recorder = Recorder::start(&mut world, &mut out, recording).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
    outcome.as_ref().expect("it runs");
    recorder.finish(&outcome).expect("finish");
    String::from_utf8(out).expect("a journal is text")
}

/// A journal's records, as they were written.
fn written(text: &str) -> Vec<Record> {
    text.lines()
        .skip(1)
        .filter_map(|line| line.split_once(' '))
        .map(|(_, record)| serde_json::from_str(record).expect("a record"))
        .collect()
}

/// A journal of `records`, linked into a chain of its own.
fn chained(records: &[Record]) -> String {
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out).expect("a journal");
    for record in records {
        writer.write(record).expect("written");
    }
    writer.flush().expect("flushed");
    drop(writer);
    String::from_utf8(out).expect("a journal is text")
}

/// Lines, each ended as a journal ends them.
fn text_of(lines: &[&str]) -> String {
    lines.iter().flat_map(|line| [*line, "\n"]).collect()
}

/// Events, without the times that differ from run to run.
fn untimed(events: Vec<Event>) -> Vec<Event> {
    events
        .into_iter()
        .map(|mut event| {
            event.at_us = 0;
            event
        })
        .collect()
}

#[test]
fn a_durable_journal_writes_each_act_down_before_it_is_made() {
    let text = record_durably();
    let journal = read(&text).expect("intact");
    assert!(journal.header.durable);
    let records = written(&text);
    let mut acts = 0;
    for (at, record) in records.iter().enumerate() {
        let Record::Event(event) = record else {
            continue;
        };
        if !is_act(event) {
            continue;
        }
        acts += 1;
        // The record before an act's event, past the payloads it refers to, is its intent.
        let before = records[..at]
            .iter()
            .rev()
            .find(|record| !matches!(record, Record::Blob(_)));
        let Some(Record::Intent(intent)) = before else {
            panic!("event {} has no intent before it", event.index);
        };
        assert_eq!(
            (intent.index, &intent.op, &intent.args),
            (event.index, &event.op, &event.args)
        );
    }
    assert_eq!(acts, 1, "the report's write");
    // What a plain recording records, a durable one records too.
    let (plain, _) = record(PROGRAM, &mut FakeWorld::standard());
    assert_eq!(
        untimed(journal.events),
        untimed(read(&plain).unwrap().events)
    );
}

#[test]
fn a_line_cut_off_as_it_was_written_is_left_out() {
    let text = record_durably();
    let lines: Vec<&str> = text.lines().collect();
    let keep = lines.len() - 3;
    let kept = text_of(&lines[..keep]);
    let torn = format!("{kept}{}", &lines[keep][..20]);
    assert!(read(&torn).is_err(), "a cut-off line is not a record");
    let (journal, length) = read_tail(&torn).expect("every whole record");
    assert_eq!(length, kept.len());
    assert_eq!(journal.records, keep - 1);
    assert!(journal.end.is_none());
    // A journal whose last line is whole is kept whole.
    let (whole, length) = read_tail(&text).expect("intact");
    assert_eq!(length, text.len());
    assert!(whole.end.is_some());
}

#[test]
fn an_act_intended_and_not_recorded_as_made_is_in_doubt() {
    let text = record_durably();
    let lines: Vec<&str> = text.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.contains("\"kind\":\"intent\""))
        .expect("an intent");
    let cut = text_of(&lines[..=at]);
    let journal = read(&cut).expect("intact as far as it goes");
    let intent = journal.in_doubt.as_ref().expect("an act in doubt");
    assert_eq!(intent.index, journal.events.len());
    assert_eq!(intent.op, "fs.write");
}

#[test]
fn intents_belong_to_durable_journals_and_each_act_to_its_intent() {
    let records = written(&record_durably());
    // In a journal that is not durable, an intent is out of place.
    let mut plain = records.clone();
    for record in &mut plain {
        if let Record::Run(header) = record {
            header.durable = false;
        }
    }
    let broken = read(&chained(&plain)).expect_err("an intent in a recording");
    assert!(broken.reason.contains("only a durable run"), "{broken}");
    // An act a durable run made with no intent before it.
    let unintended: Vec<Record> = records
        .iter()
        .filter(|record| !matches!(record, Record::Intent(_)))
        .cloned()
        .collect();
    let broken = read(&chained(&unintended)).expect_err("an act with no intent");
    assert!(
        broken.reason.contains("no intent written before it"),
        "{broken}"
    );
    // An event that is not the act intended before it.
    let mut other = records.clone();
    if let Some(Record::Intent(intent)) = other
        .iter_mut()
        .find(|record| matches!(record, Record::Intent(_)))
    {
        intent.op = "fs.read".to_string();
    }
    let broken = read(&chained(&other)).expect_err("another act");
    assert!(broken.reason.contains("not the act intended"), "{broken}");
    // A resumption settles what was in doubt; one at the wrong place is broken.
    let at = records
        .iter()
        .position(|record| matches!(record, Record::Intent(_)))
        .unwrap();
    let index = records[..at]
        .iter()
        .filter(|record| matches!(record, Record::Event(_)))
        .count();
    let resumed = |at_event| {
        Record::Resumed(Resumed {
            at_event,
            at_ms: 0,
            wyrd: "test".to_string(),
            again: None,
        })
    };
    let mut settled = records[..=at].to_vec();
    settled.push(resumed(index));
    let journal = read(&chained(&settled)).expect("a resumption after an act in doubt");
    assert!(journal.in_doubt.is_none());
    assert_eq!(journal.resumptions.len(), 1);
    let mut misplaced = records[..=at].to_vec();
    misplaced.push(resumed(index + 1));
    let broken = read(&chained(&misplaced)).expect_err("resumed at the wrong event");
    assert!(broken.reason.contains("resumes at event"), "{broken}");
}

#[test]
fn a_journal_cut_after_any_record_resumes_to_the_whole_runs_events() {
    // In-process, through `Resume`: every cut of the durable journal, resumed in a
    // standard world, ends with exactly the events the whole run recorded.
    let whole = record_durably();
    let want = untimed(read(&whole).unwrap().events);
    let lines: Vec<&str> = whole.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.contains("\"kind\":\"run\""))
        .unwrap();
    for k in header + 1..lines.len() {
        let cut = text_of(&lines[..k]);
        let (journal, kept) = read_tail(&cut).expect("as far as it goes");
        let mut out = cut.clone().into_bytes();
        out.truncate(kept);
        let mut world = FakeWorld::standard();
        let recorder = Recorder::resume(&mut world, &mut out, &journal, 0).expect("resume");
        let resumed = Resumed {
            at_event: journal.events.len(),
            at_ms: 0,
            wyrd: "test".to_string(),
            again: None,
        };
        let mut host = Resume::new(&journal, recorder, resumed);
        let parsed = parse(PROGRAM);
        let run_config = config(PROGRAM, run_config(&journal).unwrap());
        let outcome = run_in_world(&parsed.module, "main", run_config, &mut host);
        let (_, resumption) = host.finish(&outcome).expect("finished");
        assert!(
            resumption.parted.is_none(),
            "cut after line {k}: {resumption:?}"
        );
        let resumed = read(&String::from_utf8(out).unwrap()).expect("intact");
        assert_eq!(untimed(resumed.events), want, "cut after line {k}");
        assert!(resumed.end.is_some(), "cut after line {k}");
        // What the record answered was not done again: the report was written once in
        // all, by the cut-off run if its write was recorded, or by the resumed run.
        let recorded_write = journal.events.iter().any(|event| event.op == "fs.write");
        assert_eq!(
            world.wrote.len(),
            usize::from(!recorded_write),
            "cut after line {k}"
        );
    }
}

/// Record `src` running in `world` to a T0 ledger (M28), and return its text.
fn ledgered(src: &str, world: &mut FakeWorld) -> (String, Result<Run, RuntimeError>) {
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
    let mut ledger = Recorder::ledger(&mut *world, &mut out, recording(src)).expect("start");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut ledger);
    let (_, summary) = ledger.finish(&outcome).expect("finish");
    let text = String::from_utf8(out).expect("a ledger is text");
    assert_eq!(
        summary.records + 1,
        text.lines().count(),
        "every record counted"
    );
    (text, outcome)
}

#[test]
fn a_ledger_holds_what_the_journal_does_with_every_payload_by_hash() {
    let (text, outcome) = ledgered(PROGRAM, &mut FakeWorld::standard());
    assert_eq!(outcome.expect("the run succeeds").value, Value::bool(true));
    let ledger = read(&text).expect("a ledger reads back");
    assert!(ledger.header.ledger);
    assert!(ledger.blobs.is_empty(), "a ledger keeps no payload");
    // The same interactions as a recording, in the same order, as the same operations,
    // under the same authority, with the same hashes of what passed.
    let (recorded, _) = record(PROGRAM, &mut FakeWorld::standard());
    assert!(
        !recorded.contains("\"ledger\""),
        "a recording's bytes are as they were"
    );
    let journal = read(&recorded).unwrap();
    assert_eq!(ledger.events.len(), journal.events.len());
    for (kept, full) in ledger.events.iter().zip(&journal.events) {
        assert_eq!(kept.op, full.op);
        assert_eq!(kept.provenance.authority, full.provenance.authority);
        assert_eq!(kept.provenance.target, full.provenance.target);
        if kept.op == "fs.read" {
            assert_eq!(kept.result, full.result, "the text read, by its hash");
        }
    }
    assert_eq!(ledger.header.program.source, journal.header.program.source);
    assert_eq!(
        ledger.header.program.definitions,
        journal.header.program.definitions
    );
    // A secret payload is kept by nothing: not the token, nor its hash, nor the headers
    // the program sent with it.
    let env = &ledger.events[6];
    assert_eq!(env.op, "env");
    assert_eq!(env.result["ok"], weft_journal::SECRET);
    let http = &ledger.events[7];
    assert_eq!(http.args["headers"], weft_journal::SECRET);
    assert_eq!(http.args["url"], "http://api.example/v1");
    assert_eq!(http.result["ok"]["status"], 200);
    assert_ne!(journal.events[6].result["ok"], weft_journal::SECRET);
    for secret in ["s3cret-token", "hello", "fine"] {
        assert!(!text.contains(secret), "`{secret}` is not in the ledger");
    }
    // What the run gave back and printed, by their hashes.
    let end = ledger.end.as_ref().expect("the run's end");
    assert!(end.value.as_ref().is_some_and(serde_json::Value::is_string));
    assert_eq!(end.output.len(), 64);
    // It reads as what it is.
    let described = describe(&ledger.events[3], &ledger);
    assert!(described.contains("→ by hash "), "{described}");
    let described = describe(env, &ledger);
    assert!(described.contains("a secret, not kept"), "{described}");
    let json = shown(http, &ledger);
    assert_eq!(
        json["args"]["headers"],
        serde_json::json!({ "secret": true })
    );
}

/// Where a ledger's bytes go when a test watches what has arrived, and when.
struct Probe(Arc<Mutex<Vec<u8>>>);

impl Write for Probe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A disk that takes bytes and fails to keep them.
struct Failing;

impl Write for Failing {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("the disk is full"))
    }
}

fn report_config() -> RunConfig {
    config(
        PROGRAM,
        RunConfig {
            grants: Grants::parse(GRANTS).unwrap(),
            env: BTreeMap::from([("TOKEN".to_string(), None)]),
            ..RunConfig::default()
        },
    )
}

#[test]
fn a_ledger_writes_out_what_led_to_an_act_before_the_act_is_made() {
    let probe = Arc::new(Mutex::new(Vec::new()));
    let mut world = FakeWorld::standard();
    world.probe = Some(Arc::clone(&probe));
    let out = BufWriter::new(Probe(Arc::clone(&probe)));
    let mut ledger = Recorder::ledger(&mut world, out, recording(PROGRAM)).expect("start");
    // Until something reaches past the run, nothing need reach the disk.
    assert!(probe.lock().unwrap().is_empty());
    let outcome = run_in_world(&parse(PROGRAM).module, "main", report_config(), &mut ledger);
    ledger.finish(&outcome).expect("finish");
    outcome.expect("the run succeeds");
    let whole = String::from_utf8(probe.lock().unwrap().clone()).unwrap();
    let whole = read(&whole).expect("the ledger reads back");
    // When the file was written, every interaction before it was already written out:
    // the reads, the variable, and the request, though none of them is an act.
    assert_eq!(world.seen_at_write.len(), 1);
    let then = read(&world.seen_at_write[0]).expect("what had arrived reads as a ledger");
    let write = whole
        .events
        .iter()
        .position(|e| e.op == "fs.write")
        .unwrap();
    assert_eq!(then.events.len(), write);
    assert!(then.end.is_none());
    assert!(then.events.iter().any(|e| e.op == "http"));
}

#[test]
fn a_ledger_that_cannot_write_out_what_led_to_an_act_stops_it_unmade() {
    let mut world = FakeWorld::standard();
    let mut ledger = Recorder::ledger(&mut world, Failing, recording(PROGRAM)).expect("start");
    let outcome = run_in_world(&parse(PROGRAM).module, "main", report_config(), &mut ledger);
    assert!(ledger.finish(&outcome).is_err());
    let failure = outcome.expect_err("the run stops");
    assert!(
        failure
            .error
            .to_string()
            .contains("its ledger could not be written: the disk is full"),
        "{}",
        failure.error
    );
    assert!(world.wrote.is_empty(), "the act was not made");
}

/// A program whose last act is one a preview answers itself, made after a definition
/// that runs nowhere else.
const CARRIED: &str = "module carried
fn note(text: Str) -> Str {
    text ++ \"!\"
}
fn main(fs: Fs, net: Net) -> Result uses { io.fs.read, io.net } {
    let text = fs.read(\"data/in.txt\")?
    let sent = net.post(\"http://api.example/v1\", note(text))?
    Ok(sent.status)
}";

/// Every definition a record says ran, its events' and its end's.
fn everything_that_ran(journal: &Journal) -> BTreeSet<String> {
    let mut ran: BTreeSet<String> = journal
        .events
        .iter()
        .flat_map(|e| e.provenance.ran.iter().cloned())
        .collect();
    ran.extend(journal.end.iter().flat_map(|end| end.ran.iter().cloned()));
    ran
}

#[test]
fn a_ledger_beneath_a_preview_holds_what_reached_the_world_and_all_that_ran() {
    let parsed = parse(CARRIED);
    let run_config = config(
        CARRIED,
        RunConfig {
            grants: Grants::parse(ACTING_GRANTS).unwrap(),
            ..RunConfig::default()
        },
    );
    let mut world = FakeWorld::standard();
    let (mut kept, mut journaled) = (Vec::new(), Vec::new());
    let mut ledger = Recorder::ledger_of_preview(
        &mut world,
        &mut kept,
        recording_under(CARRIED, ACTING_GRANTS),
    )
    .expect("start the ledger");
    let mut previewer = Preview::start(
        &mut ledger,
        &mut journaled,
        recording_under(CARRIED, ACTING_GRANTS),
    )
    .expect("start the preview");
    let outcome = run_in_world(&parsed.module, "main", run_config, &mut previewer);
    previewer.finish(&outcome).expect("finish the preview");
    ledger.finish(&outcome).expect("finish the ledger");
    outcome.expect("the preview finishes");
    assert!(world.sent.is_empty(), "the POST was not sent");
    let (ledger, journal) = (
        read(&String::from_utf8(kept).unwrap()).unwrap(),
        read(&String::from_utf8(journaled).unwrap()).unwrap(),
    );
    // It says it is a preview's, and holds what the preview observed, not its act.
    assert!(ledger.header.ledger && ledger.header.preview);
    assert!(journal.events.iter().any(is_act));
    assert!(!ledger.events.iter().any(is_act));
    // `note` ran only before the POST, which never reached the ledger: it is carried on
    // to what did, so the ledger still has everything that ran.
    let ran = everything_that_ran(&ledger);
    assert!(ran.contains("note"), "{ran:?}");
    assert_eq!(ran, everything_that_ran(&journal));
}

#[test]
fn a_ledger_that_holds_a_payload_is_broken() {
    let (text, _) = ledgered(PROGRAM, &mut FakeWorld::standard());
    let ledger = read(&text).unwrap();
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out).unwrap();
    writer
        .write(&Record::Run(Box::new(ledger.header.clone())))
        .unwrap();
    writer.blob("hello", false).unwrap();
    writer.flush().unwrap();
    let broken = read(&String::from_utf8(out).unwrap()).expect_err("broken");
    assert_eq!(broken.record, 2);
    assert!(
        broken.reason.contains("a ledger keeps no payload"),
        "{broken:?}"
    );
}

/// A program that reads a file into a labeled field, and declassifies what it writes.
const RELEASE: &str = "module release

use std.labels.{declassify}

struct Note { text: Str @ {internal} }

fn main(fs: Fs, d: Declassify) uses { declassify, io.fs.read, io.fs.write } {
    let note = Note { text: fs.read(\"data/in.txt\").unwrap_or(\"?\") }
    let released = declassify(note.text, to: {}, using: d, reason: \"a greeting\")
    fs.write(\"out/report.txt\", released).is_ok()
}";

#[test]
fn a_declassification_is_recorded_and_a_replay_is_held_to_it() {
    let grants = &["fs.read=data", "fs.write=out", "declassify=internal"];
    let (text, recorded) = record_under(RELEASE, &mut FakeWorld::standard(), grants);
    assert_eq!(recorded.expect("the run succeeds").value, Value::bool(true));
    let journal = read(&text).unwrap();
    let event = journal
        .events
        .iter()
        .find(|event| event.op == "declassify")
        .expect("the declassification is an event");
    assert_eq!(event.args["removed"], serde_json::json!(["internal"]));
    assert_eq!(event.args["to"], serde_json::json!([]));
    assert_eq!(event.args["reason"], "a greeting");
    assert_eq!(event.provenance.operation, "Declassify.declassify");
    assert_eq!(
        event.provenance.authority,
        ["#1 `Declassify` granted for internal"]
    );
    assert_eq!(event.provenance.principal, "human:operator");
    // It changes nothing in the world, and comes before the write of what it released.
    assert!(!is_act(event));
    let write = journal.events.iter().find(|e| e.op == "fs.write").unwrap();
    assert!(event.index < write.index);
    // What was declassified is a payload the event refers to, labels and all.
    let value = journal
        .text(event.args["value"].as_str().unwrap())
        .expect("the value is kept");
    assert_eq!(
        value,
        "{\"kind\":\"str\",\"value\":\"hello\",\"labels\":[\"internal\"]}"
    );
    let described = describe(event, &journal);
    assert!(
        described
            .ends_with("taking off {internal}, leaving no label, because \"a greeting\" → done"),
        "{described}"
    );

    // A faithful replay parts from nothing.
    assert_eq!(replay(&journal, RELEASE).0, None);
    // Another reason, other labels left, or no declassification at all: each parts from
    // the record where the declassification was.
    let at = format!("event {}", event.index);
    let edited = RELEASE.replace("a greeting", "another reason");
    let divergence = replay(&journal, &edited).0.expect("the reason differs");
    assert_eq!(divergence.at, at);
    assert!(
        divergence.recorded.contains("because \"a greeting\""),
        "{divergence:?}"
    );
    assert!(
        divergence.replayed.contains("because \"another reason\""),
        "{divergence:?}"
    );
    let edited = RELEASE.replace("to: {}", "to: {reviewed}");
    let divergence = replay(&journal, &edited).0.expect("what it leaves differs");
    assert_eq!(divergence.at, at);
    assert!(
        divergence.replayed.contains("leaving {reviewed}"),
        "{divergence:?}"
    );
    let edited = RELEASE.replace(
        "declassify(note.text, to: {}, using: d, reason: \"a greeting\")",
        "note.text",
    );
    let divergence = replay(&journal, &edited)
        .0
        .expect("it no longer declassifies");
    assert_eq!(divergence.at, at);
}

#[test]
fn a_durable_run_cut_anywhere_resumes_with_its_declassification_made_once() {
    // A declassification is not an act, so nothing is intended for it. Cut before it, a
    // resumed run makes it; cut after it, the record answers. Either way the journal
    // ends with the whole run's events, the declassification among them once.
    let grants = ["fs.read=data", "fs.write=out", "declassify=internal"];
    let parsed = parse(RELEASE);
    let whole = {
        let run_config = config(
            RELEASE,
            RunConfig {
                grants: Grants::parse(&grants).unwrap(),
                env: BTreeMap::from([("TOKEN".to_string(), None)]),
                ..RunConfig::default()
            },
        );
        let mut world = FakeWorld::standard();
        let mut out = Vec::new();
        let mut recording = recording_under(RELEASE, &grants);
        recording.durable = true;
        let mut recorder = Recorder::start(&mut world, &mut out, recording).expect("start");
        let outcome = run_in_world(&parsed.module, "main", run_config, &mut recorder);
        outcome.as_ref().expect("it runs");
        recorder.finish(&outcome).expect("finish");
        String::from_utf8(out).expect("a journal is text")
    };
    let want = untimed(read(&whole).unwrap().events);
    let made = |events: &[Event]| events.iter().filter(|e| e.op == "declassify").count();
    assert_eq!(made(&want), 1);
    // The one intent is the write's: the declassification has none.
    let intents: Vec<&str> = whole
        .lines()
        .filter(|line| line.contains("\"kind\":\"intent\""))
        .collect();
    assert_eq!(intents.len(), 1, "{intents:?}");
    assert!(intents[0].contains("\"op\":\"fs.write\""), "{intents:?}");

    let lines: Vec<&str> = whole.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.contains("\"kind\":\"run\""))
        .unwrap();
    for k in header + 1..lines.len() {
        let cut = text_of(&lines[..k]);
        let (journal, kept) = read_tail(&cut).expect("as far as it goes");
        let mut out = cut.clone().into_bytes();
        out.truncate(kept);
        let mut world = FakeWorld::standard();
        let recorder = Recorder::resume(&mut world, &mut out, &journal, 0).expect("resume");
        let resumed = Resumed {
            at_event: journal.events.len(),
            at_ms: 0,
            wyrd: "test".to_string(),
            again: None,
        };
        let mut host = Resume::new(&journal, recorder, resumed);
        let run_config = config(RELEASE, run_config(&journal).unwrap());
        let outcome = run_in_world(&parsed.module, "main", run_config, &mut host);
        let (_, resumption) = host.finish(&outcome).expect("finished");
        assert!(
            resumption.parted.is_none(),
            "cut after line {k}: {resumption:?}"
        );
        let resumed = read(&String::from_utf8(out).unwrap()).expect("intact");
        assert_eq!(untimed(resumed.events), want, "cut after line {k}");
        assert!(resumed.end.is_some(), "cut after line {k}");
    }
}

#[test]
fn a_ledger_writes_a_declassification_out_as_it_is_made() {
    let probe = Arc::new(Mutex::new(Vec::new()));
    let out = BufWriter::new(Probe(Arc::clone(&probe)));
    let grants = ["fs.read=data", "fs.write=out", "declassify=internal"];
    let mut world = FakeWorld::standard();
    let mut ledger =
        Recorder::ledger(&mut world, out, recording_under(RELEASE, &grants)).expect("start");
    let told = |operation: &str| Provenance {
        operation: operation.to_string(),
        ..Provenance::default()
    };
    // An observation waits: it led to nothing in the world yet.
    ledger.provenance(&told("Fs.read"));
    let _ = ledger.fs_read(Path::new("/work/data/in.txt"));
    assert!(probe.lock().unwrap().is_empty());
    // A declassification does not wait. Whatever its result is then sent with, an act
    // or only a request that reads, the ledger already holds it and what led to it.
    ledger.provenance(&told("Declassify.declassify"));
    ledger.declassify(&Declassification {
        removed: vec!["internal".to_string()],
        to: Vec::new(),
        reason: "a greeting".to_string(),
        value: "{}".to_string(),
    });
    let arrived = String::from_utf8(probe.lock().unwrap().clone()).unwrap();
    let then = read(&arrived).expect("what had arrived reads as a ledger");
    let ops: Vec<&str> = then.events.iter().map(|e| e.op.as_str()).collect();
    assert_eq!(ops, ["fs.read", "declassify"]);
    assert!(then.header.ledger && then.end.is_none());
}

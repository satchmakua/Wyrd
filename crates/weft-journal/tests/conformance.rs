//! The journal format's conformance corpus (M31.8): journals and ledgers as Weft writes
//! them, broken ones made from them a rule at a time, the verdict each must get, and the
//! specification (`docs/spec/journal.md`) held to all of it.
//!
//! The corpus is `conformance/journal/`. These tests make every case again, from a world
//! that answers every operation the same way each time, and hold the files there to what
//! they make, byte for byte, and Weft's reader to every verdict. To make the corpus anew,
//! after a change to what Weft writes, run
//! `WYRD_BLESS=1 cargo test -p weft-journal --test conformance` and read the difference.
//! The specification is held both ways: Weft writes nothing it does not name, and the
//! corpus holds everything it names.
//!
//! The corpus holds two forms of a run that handled labeled data (M35). The cases whose
//! names begin `sealed` or `shredded` are as Weft records one now: each payload that
//! carries a label sealed under a key, here a published one. The others are as Weft
//! recorded one before payloads were sealed, with those payloads in the clear. Weft no
//! longer writes that form, so they are made by recording the run without its labels and
//! putting the labels back on its events ([`BeforeSealing`]). They are byte for byte what
//! the corpus held before sealing, and a reader gives them the verdicts it gave.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value as Json;
use weft_journal::{
    read, read_bytes, redact, Blob, Ceiling, Cipher, Clock, CredentialNote, Definition, End,
    EnvVar, Event, Header, Intent, Journal, Key, KeyNote, Preview, PrincipalRecord, ProcessNote,
    Program, Record, Recorder, Recording, Redaction, Resume, Resumed, Rule, Sealed, Sealer,
    Tombstone, Writer, MAGIC,
};
use wyrd_eval::{
    ActorStats, Citation, Declassification, EvalError, Evidence, Host, HttpRequest, HttpResponse,
    ModelAnswer, ModelCall, NativeStats, Price, Principal, Provenance, Run, RuntimeError, Value,
};

// --- The world ------------------------------------------------------------------------

/// When every run here was recorded, and what the real clock reads: 2026-12-01 00:00 UTC.
const NOW_MS: i64 = 1_796_083_200_000;

/// The toolchain version every header names: the corpus stays the same across releases.
const WYRD: &str = "0.1.0";

/// What a cited file held. Its hashes come from the real host, which hashes the file.
const CITED: &str = "gatecheck: 12 passed, 0 failed\n";

/// A world that answers every interaction the same way each time, or fails each one.
struct Scripted {
    fail: bool,
    cited: Evidence,
}

impl Scripted {
    fn new(fail: bool) -> Self {
        Scripted {
            fail,
            cited: cited(),
        }
    }

    fn answer<T>(&self, made: T, why: &str) -> Result<T, String> {
        if self.fail {
            Err(why.to_string())
        } else {
            Ok(made)
        }
    }
}

/// The evidence the scripted world cites: [`CITED`], hashed by the real host. Made once,
/// since the tests here run at once and each makes the corpus.
fn cited() -> Evidence {
    static CITED_ONCE: OnceLock<Evidence> = OnceLock::new();
    CITED_ONCE
        .get_or_init(|| {
            let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("conformance");
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("cited.txt");
            fs::write(&path, CITED).unwrap();
            weft_host::digest(&path).unwrap()
        })
        .clone()
}

impl Host for Scripted {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        PathBuf::from(format!("/work/{path}"))
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        let real = PathBuf::from(format!("/work/{path}"));
        self.answer(real, "no such directory")
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        // Characters outside ASCII, and a tab, so the text is escaped and hashed as UTF-8.
        let text = "id\ttitle\n1\tcrash on start: naïve café ✓\n2\thow do I log in?\n";
        self.answer(text.to_string(), "no such file")
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        self.answer((), "the disk is full")
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        let names = vec!["1.txt".to_string(), "2.txt".to_string()];
        self.answer(names, "no such directory")
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        !self.fail
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let status = if request.method == "GET" { 200 } else { 201 };
        let response = HttpResponse {
            status,
            headers: vec![
                ("content-type".to_string(), "application/json".to_string()),
                ("x-account-id".to_string(), "acct-7".to_string()),
            ],
            body: "{\"number\":42}".to_string(),
        };
        self.answer(response, "connection refused")
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        let answer = ModelAnswer {
            text: "bug".to_string(),
            input_tokens: 31,
            output_tokens: 1,
            stop: "end".to_string(),
        };
        self.answer(answer, "the model service answered 529: overloaded")
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        (!self.fail).then(|| "s3cret-token".to_string())
    }

    fn now_ms(&mut self) -> i64 {
        NOW_MS
    }

    fn sleep_ms(&mut self, _ms: u64) {}

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    fn cite(&mut self, _citation: &Citation) -> Result<Evidence, String> {
        self.answer(self.cited.clone(), "no such file")
    }
}

// --- What a run was ---------------------------------------------------------------------

const SOURCE: &str = "module triage\n\nfn main(fs: Fs, net: Net) -> Str uses { io.fs.read, \
                      io.fs.write, io.net } {\n    report(fs)\n}\n";

/// A recording with every part of a header set that a run of Wyrd can set.
fn recording() -> Recording {
    let policies = wyrd_check::policy::read(
        "policy GitHubOnly {\n    require net.hosts within [\"api.github.com\"]\n}\n",
    );
    assert!(policies.diagnostics.is_empty());
    let policies = wyrd_check::policy::Policies::new(policies.policies).unwrap();
    Recording {
        wyrd: WYRD.to_string(),
        recorded_at_ms: NOW_MS,
        program_path: "triage.wy".to_string(),
        source: SOURCE.to_string(),
        definitions: vec![Definition {
            kind: "fn".to_string(),
            name: "main".to_string(),
            hash: weft_journal::blob_hash("fn main"),
        }],
        entry: "main".to_string(),
        grants: vec![
            "fs.read=data".to_string(),
            "fs.write=out".to_string(),
            "net=api.github.com".to_string(),
        ],
        env: vec![
            (
                "GITHUB_REPO".to_string(),
                Some("satchmakua/Wyrd".to_string()),
            ),
            ("TOKEN".to_string(), None),
        ],
        seed: 7,
        max_steps: 10_000_000,
        clock: Clock {
            real: true,
            start_ms: 0,
        },
        cwd: "/work".to_string(),
        principal: Principal::parse("human:satchel/agent:triage").unwrap(),
        credentials: vec![CredentialNote {
            authority: "api.github.com".to_string(),
            header: "authorization".to_string(),
            env: "GITHUB_AUTH".to_string(),
        }],
        process: None,
        durable: false,
        policies: policies.notes(),
        labels: vec!["private=net:api.github.com".to_string()],
        clearances: vec!["private=fs:/work/out".to_string()],
    }
}

/// A process's recording, as a session makes one (§11 of the specification).
fn process_recording() -> Recording {
    Recording {
        program_path: "agent.py".to_string(),
        source: "import weft\n".to_string(),
        definitions: Vec::new(),
        entry: "process".to_string(),
        env: Vec::new(),
        seed: 0,
        max_steps: 0,
        policies: Vec::new(),
        labels: Vec::new(),
        clearances: Vec::new(),
        process: Some(ProcessNote {
            sdk: "weft-python 0.1.0".to_string(),
            ceiling: vec![
                Ceiling {
                    guarantee: "journal".to_string(),
                    granularity: "every call made through the session".to_string(),
                },
                Ceiling {
                    guarantee: "replay".to_string(),
                    granularity: "per call".to_string(),
                },
            ],
            net_requests: Some(10),
        }),
        ..recording()
    }
}

/// What the program was doing when it reached the host: provenance with every part set.
fn provenance(operation: &str, target: &str) -> Provenance {
    Provenance {
        operation: operation.to_string(),
        target: target.to_string(),
        authority: vec![
            "the operator's grant `fs.read=data`".to_string(),
            "attenuated to `data/issues`".to_string(),
        ],
        principal: "human:satchel/agent:triage".to_string(),
        actor: "reader".to_string(),
        calls: vec!["main".to_string(), "report".to_string()],
        ran: vec!["main".to_string()],
        labels_in: vec!["private".to_string()],
        labels_out: vec!["private".to_string()],
    }
}

/// An ambient operation's provenance: no capability, so no authority.
fn ambient(operation: &str, target: &str) -> Provenance {
    Provenance {
        operation: operation.to_string(),
        target: target.to_string(),
        authority: Vec::new(),
        principal: "human:satchel/agent:triage".to_string(),
        actor: String::new(),
        calls: vec!["main".to_string()],
        ran: Vec::new(),
        labels_in: Vec::new(),
        labels_out: Vec::new(),
    }
}

fn get(url: &str) -> HttpRequest {
    HttpRequest {
        method: "GET",
        url: url.to_string(),
        headers: vec![("accept".to_string(), "application/json".to_string())],
        body: None,
    }
}

fn post(url: &str, body: &str) -> HttpRequest {
    HttpRequest {
        method: "POST",
        url: url.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: Some(body.to_string()),
    }
}

fn ask() -> ModelCall {
    ModelCall {
        provider: "anthropic".to_string(),
        model: "claude-opus-5-5".to_string(),
        endpoint: "https://api.anthropic.com/v1/messages".to_string(),
        system: Some("Answer with one word: bug or question.".to_string()),
        prompt: "crash on start".to_string(),
        max_tokens: 16,
        price: Some(Price {
            input: 4_000,
            output: 20_000,
        }),
    }
}

fn citation() -> Citation {
    Citation {
        path: "evidence/gatecheck-run.txt".to_string(),
        real: PathBuf::from("/work/evidence/gatecheck-run.txt"),
        kind: "gatecheck.report".to_string(),
    }
}

/// A declassification as a run makes one: the report's text, which carried the label of
/// where its data came from, released as `internal`.
fn declassification() -> Declassification {
    Declassification {
        removed: vec!["private".to_string()],
        to: vec!["internal".to_string()],
        reason: "aggregate, k>=50".to_string(),
        value: "{\"kind\":\"str\",\"value\":\"1 bug, 1 question\",\"labels\":[\"private\"]}"
            .to_string(),
    }
}

/// Every operation a host answers, once, each with what the program was doing.
fn every_operation(host: &mut dyn Host) {
    let data = Path::new("/work/data");
    let read = Path::new("/work/data/issues.tsv");
    let report = Path::new("/work/out/report.txt");
    host.provenance(&provenance("grant", "fs.read=data"));
    let _ = host.fs_resolve("data");
    host.provenance(&provenance("Fs.list", "data"));
    let _ = host.fs_list(data);
    host.provenance(&provenance("Fs.exists", "data/issues.tsv"));
    let _ = host.fs_exists(read);
    host.provenance(&provenance("Fs.read", "data/issues.tsv"));
    let _ = host.fs_read(read);
    host.provenance(&ambient("env.get", "TOKEN"));
    let _ = host.env("TOKEN");
    host.provenance(&ambient("clock.now", ""));
    let _ = host.now_ms();
    host.provenance(&ambient("clock.sleep", ""));
    host.sleep_ms(250);
    host.provenance(&provenance(
        "Net.get",
        "https://api.github.com/repos/satchmakua/Wyrd",
    ));
    let _ = host.http(&get("https://api.github.com/repos/satchmakua/Wyrd"));
    host.provenance(&provenance("Model.complete", "anthropic/claude-opus-5-5"));
    let _ = host.model(&ask());
    host.provenance(&provenance("tool", "label"));
    let _ = host.tool("label", "{\"text\":\"crash on start\"}", &mut || {
        Ok("bug".to_string())
    });
    host.provenance(&provenance("Fs.cite", "evidence/gatecheck-run.txt"));
    let _ = host.cite(&citation());
    host.provenance(&provenance("Declassify.declassify", ""));
    host.declassify(&declassification());
    host.provenance(&provenance(
        "Net.post",
        "https://api.github.com/repos/satchmakua/Wyrd",
    ));
    let _ = host.http(&post(
        "https://api.github.com/repos/satchmakua/Wyrd/issues/1/labels",
        "{\"labels\":[\"bug\"]}",
    ));
    host.provenance(&provenance("Fs.write", "out/report.txt"));
    let _ = host.fs_write(report, "1 bug, 1 question\n");
}

/// A durable run's interactions: a read, then two acts.
fn durable_run(host: &mut dyn Host) {
    host.provenance(&provenance("Fs.read", "data/issues.tsv"));
    let _ = host.fs_read(Path::new("/work/data/issues.tsv"));
    host.provenance(&provenance("Fs.write", "out/report.txt"));
    let _ = host.fs_write(Path::new("/work/out/report.txt"), "1 bug, 1 question\n");
    host.provenance(&provenance(
        "Net.post",
        "https://api.github.com/repos/satchmakua/Wyrd",
    ));
    let _ = host.http(&post(
        "https://api.github.com/repos/satchmakua/Wyrd/issues/1/labels",
        "{\"labels\":[\"bug\"]}",
    ));
}

/// What the interpreter says ran after the last interaction.
fn the_end(host: &mut dyn Host) {
    host.provenance(&Provenance {
        operation: "end".to_string(),
        ran: vec!["main".to_string(), "report".to_string()],
        ..Provenance::default()
    });
}

/// A run that returned.
fn finished() -> Run {
    Run {
        value: Value::str("1 bug, 1 question"),
        output: vec!["labelled 1 issue".to_string()],
        performances: 12,
        native: NativeStats::default(),
        actors: ActorStats::default(),
    }
}

/// A run that stopped with an error.
fn failed() -> Result<Run, RuntimeError> {
    Err(RuntimeError {
        error: EvalError::Unbound("report".to_string()),
        span: wyrd_syntax::Span { start: 60, end: 66 },
        output: vec!["reading issues".to_string()],
        repair: None,
    })
}

// --- Writing journals ---------------------------------------------------------------------

/// A journal's text, with its times made the same each time they are written: an event at
/// a millisecond per index, the end a millisecond after the last. Every record is otherwise
/// as written, and the chain is linked again.
fn fixed(text: &str) -> String {
    let records = records_of(text)
        .into_iter()
        .map(|record| match record {
            Record::Event(mut event) => {
                event.at_us = u64::try_from(event.index + 1).unwrap() * 1000;
                Record::Event(event)
            }
            Record::End(mut end) => {
                end.duration_us = u64::try_from(end.events + 1).unwrap() * 1000;
                Record::End(end)
            }
            other => other,
        })
        .collect::<Vec<_>>();
    chained(&records)
}

/// A journal's records, as written.
fn records_of(text: &str) -> Vec<Record> {
    payloads(text)
        .iter()
        .map(|payload| serde_json::from_str(payload).expect("a record"))
        .collect()
}

/// A journal of `records`, linked as Weft's writer links them.
fn chained(records: &[Record]) -> String {
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out).unwrap();
    for record in records {
        writer.write(record).unwrap();
    }
    writer.flush().unwrap();
    drop(writer);
    String::from_utf8(out).unwrap()
}

/// A journal's payloads, in order.
fn payloads(text: &str) -> Vec<String> {
    text.lines()
        .skip(1)
        .map(|line| line.split_once(' ').expect("a record").1.to_string())
        .collect()
}

/// `payloads`, each linked to the one before it: a journal rewritten consistently, as
/// anyone who can write the file can rewrite it.
fn relinked(payloads: &[String]) -> String {
    let mut prev = blake3::hash(MAGIC.as_bytes());
    let mut out = format!("{MAGIC}\n");
    for payload in payloads {
        let mut hasher = blake3::Hasher::new();
        hasher.update(prev.as_bytes());
        hasher.update(payload.as_bytes());
        prev = hasher.finalize();
        let _ = writeln!(out, "{} {payload}", prev.to_hex());
    }
    out
}

// --- Before sealing ----------------------------------------------------------------------

/// The labels one interaction carried: what it sent, what it was answered with, and, of
/// a declassification, what it took off and left on.
#[derive(Clone, Debug, Default)]
struct Carried {
    labels_in: Vec<String>,
    labels_out: Vec<String>,
    declassified: Option<(Vec<String>, Vec<String>)>,
}

/// A host that hands a recorder each interaction without its labels, and keeps them, in
/// order. A recorder writes no payload that carries a label in the clear (M35), and a
/// journal from before sealing held exactly that: the same records, the labels on their
/// events, the payloads plain. So such a journal is made by recording the run without
/// its labels, and writing them back on the events they belong to ([`labeled`]).
struct BeforeSealing<'h> {
    inner: &'h mut dyn Host,
    /// What the interaction being made carries.
    next: Carried,
    /// What each interaction carried, by its event's index.
    carried: Vec<Carried>,
}

impl BeforeSealing<'_> {
    /// Note that the interaction being made is an event, and what it carried.
    fn made(&mut self) {
        self.carried.push(self.next.clone());
    }
}

impl Host for BeforeSealing<'_> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        self.inner.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.made();
        self.inner.fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.made();
        self.inner.fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.made();
        self.inner.fs_write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.made();
        self.inner.fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.made();
        self.inner.fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.made();
        self.inner.http(request)
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        self.made();
        self.inner.model(call)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.made();
        self.inner.env(name)
    }

    fn now_ms(&mut self) -> i64 {
        self.made();
        self.inner.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.made();
        self.inner.sleep_ms(ms);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        self.made();
        self.inner.tool(name, args, run)
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        self.made();
        self.inner.cite(citation)
    }

    fn declassify(&mut self, act: &Declassification) {
        self.next.declassified = Some((act.removed.clone(), act.to.clone()));
        self.made();
        self.inner.declassify(&Declassification {
            removed: Vec::new(),
            to: Vec::new(),
            ..act.clone()
        });
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.next = Carried {
            labels_in: provenance.labels_in.clone(),
            labels_out: provenance.labels_out.clone(),
            declassified: None,
        };
        self.inner.provenance(&Provenance {
            labels_in: Vec::new(),
            labels_out: Vec::new(),
            ..provenance.clone()
        });
    }

    fn halted(&mut self) -> Option<String> {
        self.inner.halted()
    }
}

/// Drive a run into `host` as one was recorded before sealing, and give what each of its
/// interactions carried.
fn before_sealing(host: &mut dyn Host, drive: impl FnOnce(&mut dyn Host)) -> Vec<Carried> {
    let mut plain = BeforeSealing {
        inner: host,
        next: Carried::default(),
        carried: Vec::new(),
    };
    drive(&mut plain);
    plain.carried
}

/// A journal recorded through [`BeforeSealing`], with what each event carried written
/// back on it, and the chain linked again: the journal as it was before sealing, its
/// labeled payloads in the clear.
fn labeled(text: &str, carried: &[Carried]) -> String {
    let records = records_of(text)
        .into_iter()
        .map(|record| match record {
            Record::Event(mut event) => {
                let carried = &carried[event.index];
                event.provenance.labels_in.clone_from(&carried.labels_in);
                event.provenance.labels_out.clone_from(&carried.labels_out);
                if let Some((removed, to)) = &carried.declassified {
                    assert_eq!(event.op, "declassify");
                    event.args["removed"] = serde_json::json!(removed);
                    event.args["to"] = serde_json::json!(to);
                }
                Record::Event(event)
            }
            other => other,
        })
        .collect::<Vec<_>>();
    chained(&records)
}

fn recorded(drive: impl FnOnce(&mut dyn Host), outcome: &Result<Run, RuntimeError>) -> String {
    recorded_as(recording(), false, drive, outcome)
}

fn recorded_as(
    recording: Recording,
    fail: bool,
    drive: impl FnOnce(&mut dyn Host),
    outcome: &Result<Run, RuntimeError>,
) -> String {
    let (text, carried) = recorded_plain(recording, fail, drive, outcome);
    labeled(&text, &carried)
}

/// A run recorded without its labels, and what each of its interactions carried.
fn recorded_plain(
    recording: Recording,
    fail: bool,
    drive: impl FnOnce(&mut dyn Host),
    outcome: &Result<Run, RuntimeError>,
) -> (String, Vec<Carried>) {
    let mut out = Vec::new();
    let mut recorder = Recorder::start(Scripted::new(fail), &mut out, recording).unwrap();
    let carried = before_sealing(&mut recorder, drive);
    the_end(&mut recorder);
    recorder.finish(outcome).unwrap();
    (fixed(&String::from_utf8(out).unwrap()), carried)
}

/// A durable run, without its labels, and what each of its interactions carried.
fn durable_plain() -> (String, Vec<Carried>) {
    let mut recording = recording();
    recording.durable = true;
    recorded_plain(recording, false, durable_run, &Ok(finished()))
}

fn durable() -> String {
    let (text, carried) = durable_plain();
    labeled(&text, &carried)
}

/// A durable journal as a run killed while its last act was in flight leaves it:
/// everything up to and including that act's intent, which was synced before the act
/// was made.
fn stopped_in_flight(durable: &str) -> String {
    let lines: Vec<&str> = durable.lines().collect();
    let intent = lines
        .iter()
        .rposition(|line| line.contains("{\"kind\":\"intent\""))
        .unwrap();
    lines_of(&lines[..=intent])
}

/// `durable`, killed while its last act was in flight.
fn durable_in_doubt() -> String {
    stopped_in_flight(&durable())
}

/// Where a run that stopped at `at_event` was resumed.
fn resumption(at_event: usize) -> Resumed {
    Resumed {
        at_event,
        at_ms: NOW_MS + 60_000,
        wyrd: WYRD.to_string(),
        again: Some(
            "sending `POST https://api.github.com/repos/satchmakua/Wyrd/issues/1/labels`, sent \
             again as the operator said to"
                .to_string(),
        ),
    }
}

/// `durable_in_doubt`, resumed: the act in flight made again, and the run finished.
fn durable_resumed() -> String {
    let stopped = stopped_in_flight(&durable_plain().0);
    let journal = read(&stopped).unwrap();
    let mut out = Vec::new();
    let recorder = Recorder::resume(Scripted::new(false), &mut out, &journal, NOW_MS).unwrap();
    let mut resume = Resume::new(&journal, recorder, resumption(journal.events.len()));
    let carried = before_sealing(&mut resume, durable_run);
    the_end(&mut resume);
    let (_, resumption) = resume.finish(&Ok(finished())).unwrap();
    assert!(resumption.parted.is_none(), "{:?}", resumption.parted);
    labeled(
        &fixed(&(stopped + &String::from_utf8(out).unwrap())),
        &carried,
    )
}

/// What a preview's run does: a read, a declassification, a write, and what it reads
/// back of its own write.
fn previewed_run(preview: &mut dyn Host) {
    let report = Path::new("/work/out/report.txt");
    preview.provenance(&provenance("Fs.read", "data/issues.tsv"));
    let _ = preview.fs_read(Path::new("/work/data/issues.tsv"));
    // A declassification is the previewed run's own, and is made: it is not an act.
    preview.provenance(&provenance("Declassify.declassify", ""));
    preview.declassify(&declassification());
    preview.provenance(&provenance("Fs.write", "out/report.txt"));
    let _ = preview.fs_write(report, "1 bug, 1 question\n");
    preview.provenance(&provenance("Fs.exists", "out/report.txt"));
    let _ = preview.fs_exists(report);
    preview.provenance(&provenance("Fs.read", "out/report.txt"));
    let _ = preview.fs_read(report);
    preview.provenance(&provenance("Fs.cite", "out/report.txt"));
    let _ = preview.cite(&Citation {
        path: "out/report.txt".to_string(),
        real: report.to_path_buf(),
        kind: "wyrd.report".to_string(),
    });
    preview.provenance(&ambient("clock.sleep", ""));
    preview.sleep_ms(1000);
    preview.provenance(&provenance(
        "Net.post",
        "https://api.github.com/repos/satchmakua/Wyrd",
    ));
    let _ = preview.http(&post(
        "https://api.github.com/repos/satchmakua/Wyrd/issues/1/labels",
        "{\"labels\":[\"bug\"]}",
    ));
}

fn preview() -> String {
    let mut out = Vec::new();
    let mut preview = Preview::start(Scripted::new(false), &mut out, recording()).unwrap();
    let carried = before_sealing(&mut preview, previewed_run);
    the_end(&mut preview);
    preview.finish(&Ok(finished())).unwrap();
    labeled(&fixed(&String::from_utf8(out).unwrap()), &carried)
}

fn ledger() -> String {
    let mut out = Vec::new();
    let mut ledger = Recorder::ledger(Scripted::new(false), &mut out, recording()).unwrap();
    let carried = before_sealing(&mut ledger, every_operation);
    the_end(&mut ledger);
    ledger.finish(&Ok(finished())).unwrap();
    labeled(&fixed(&String::from_utf8(out).unwrap()), &carried)
}

// --- Sealed ------------------------------------------------------------------------------

/// The key every sealed case is under: 32 bytes of 7. It is published (`seal.json`), so
/// that a second reader can open what the corpus seals. Nothing real is recorded under it.
const KEY_BYTE: u8 = 7;

/// The corpus's key, with the host's cipher.
fn sealer() -> Sealer {
    let cipher = Cipher {
        seal: weft_host::seal::seal,
        open: weft_host::seal::open,
    };
    Sealer::new(Key::from_bytes([KEY_BYTE; 32]), cipher)
}

/// A run recorded as Weft records one now: what carries a label sealed under the key.
fn sealed_as(recording: Recording, drive: impl FnOnce(&mut dyn Host)) -> String {
    let mut out = Vec::new();
    let mut recorder = Recorder::start(Scripted::new(false), &mut out, recording)
        .unwrap()
        .with_keys(Box::new(sealer()));
    drive(&mut recorder);
    the_end(&mut recorder);
    recorder.finish(&Ok(finished())).unwrap();
    fixed(&String::from_utf8(out).unwrap())
}

fn sealed_durable() -> String {
    let mut recording = recording();
    recording.durable = true;
    sealed_as(recording, durable_run)
}

/// A sealed durable run, killed while its last act was in flight and resumed with its
/// key: what it goes on to record is sealed under the same one.
fn sealed_resumed() -> String {
    let stopped = stopped_in_flight(&sealed_durable());
    let mut journal = read(&stopped).unwrap();
    journal.open(&sealer()).unwrap();
    let mut out = Vec::new();
    let recorder = Recorder::resume(Scripted::new(false), &mut out, &journal, NOW_MS).unwrap();
    let mut resume = Resume::new(&journal, recorder, resumption(journal.events.len()));
    durable_run(&mut resume);
    the_end(&mut resume);
    let (_, resumption) = resume.finish(&Ok(finished())).unwrap();
    assert!(resumption.parted.is_none(), "{:?}", resumption.parted);
    fixed(&(stopped + &String::from_utf8(out).unwrap()))
}

fn sealed_ledger() -> String {
    let mut out = Vec::new();
    let mut ledger = Recorder::ledger(Scripted::new(false), &mut out, recording())
        .unwrap()
        .with_keys(Box::new(sealer()));
    every_operation(&mut ledger);
    the_end(&mut ledger);
    ledger.finish(&Ok(finished())).unwrap();
    fixed(&String::from_utf8(out).unwrap())
}

/// The tombstone of `text`'s key: destroyed a day after the run, by a person, under an
/// authority they stated.
fn tombstone_of(text: &str) -> Tombstone {
    let journal = read(text).unwrap();
    Tombstone {
        key: journal.key.clone().expect("the file names a key"),
        at_ms: NOW_MS + 86_400_000,
        by: "human:satchel".to_string(),
        authority: "retention policy 7, request 41".to_string(),
        payloads: journal.keyed,
        labels: journal.sealed_labels(),
        wyrd: WYRD.to_string(),
    }
}

/// `text` with its key destroyed: the same records, and then the tombstone.
fn shredded(text: &str) -> String {
    let mut records = records_of(text);
    records.push(Record::Tombstone(tombstone_of(text)));
    chained(&records)
}

/// A record's payload, as Weft writes it.
fn payload_of(record: &Record) -> String {
    serde_json::to_string(record).unwrap()
}

fn process() -> String {
    recorded_as(
        process_recording(),
        false,
        |host| {
            host.provenance(&provenance("tool", "label"));
            let _ = host.tool("label", "\"crash on start\"", &mut || Ok("bug".to_string()));
            host.provenance(&provenance("Fs.read", "data/issues.tsv"));
            let _ = host.fs_read(Path::new("/work/data/issues.tsv"));
            host.provenance(&provenance("Fs.cite", "evidence/gatecheck-run.txt"));
            let _ = host.cite(&citation());
        },
        &Ok(Run {
            value: Value::Unit,
            output: Vec::new(),
            performances: 3,
            native: NativeStats::default(),
            actors: ActorStats::default(),
        }),
    )
}

fn redacted(of: &str) -> String {
    let journal = read(of).unwrap();
    let mut out = Vec::new();
    redact(&journal, &["X-Account-Id".to_string()], &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

/// The smallest whole journal: a run that touched nothing.
fn smallest() -> String {
    let mut recording = recording();
    recording.env = Vec::new();
    recording.credentials = Vec::new();
    recording.policies = Vec::new();
    recording.labels = Vec::new();
    recording.clearances = Vec::new();
    recording.grants = Vec::new();
    recording.clock = Clock {
        real: false,
        start_ms: NOW_MS,
    };
    recording.source = "module hello\n\nfn main() -> Str = \"hello\"\n".to_string();
    recording.program_path = "hello.wy".to_string();
    recording.definitions = vec![Definition {
        kind: "fn".to_string(),
        name: "main".to_string(),
        hash: weft_journal::blob_hash("fn main() -> Str = \"hello\""),
    }];
    let mut out = Vec::new();
    let mut recorder = Recorder::start(Scripted::new(false), &mut out, recording).unwrap();
    recorder.provenance(&Provenance {
        operation: "end".to_string(),
        ran: vec!["main".to_string()],
        ..Provenance::default()
    });
    let outcome = Ok(Run {
        value: Value::str("hello"),
        output: Vec::new(),
        performances: 0,
        native: NativeStats::default(),
        actors: ActorStats::default(),
    });
    recorder.finish(&outcome).unwrap();
    fixed(&String::from_utf8(out).unwrap())
}

// --- Breaking journals -------------------------------------------------------------------

/// The record of `text` whose payload contains `needle`, counting from 1.
fn record_with(text: &str, needle: &str) -> usize {
    let found: Vec<usize> = payloads(text)
        .iter()
        .enumerate()
        .filter(|(_, payload)| payload.contains(needle))
        .map(|(at, _)| at + 1)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "`{needle}` is in records {found:?} of\n{text}"
    );
    found[0]
}

/// `text` with one record's payload changed by `edit`, and the chain linked again.
fn rewritten(text: &str, record: usize, edit: impl FnOnce(&str) -> String) -> String {
    let mut all = payloads(text);
    all[record - 1] = edit(&all[record - 1]);
    relinked(&all)
}

/// `payload` with `from` replaced by `to`, where `from` occurs exactly once.
fn replaced(payload: &str, from: &str, to: &str) -> String {
    assert_eq!(payload.matches(from).count(), 1, "`{from}` in {payload}");
    payload.replacen(from, to, 1)
}

/// A journal's lines, each ended with LF.
fn lines_of(lines: &[&str]) -> String {
    lines.iter().flat_map(|line| [*line, "\n"]).collect()
}

// --- The corpus ----------------------------------------------------------------------------

/// The verdict a case must get.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Verdict {
    Intact {
        records: usize,
        events: usize,
        head: String,
        complete: bool,
        durable: bool,
        ledger: bool,
        in_doubt: Option<usize>,
        resumptions: usize,
        derived_from: Option<String>,
        key: Option<String>,
        sealed: usize,
        shredded: bool,
    },
    Broken {
        record: usize,
        rule: Rule,
    },
}

impl Verdict {
    fn of(journal: &Journal) -> Verdict {
        Verdict::Intact {
            records: journal.records,
            events: journal.events.len(),
            head: journal.head.clone(),
            complete: journal.end.is_some(),
            durable: journal.header.durable,
            ledger: journal.header.ledger,
            in_doubt: journal.in_doubt.as_ref().map(|intent| intent.index),
            resumptions: journal.resumptions.len(),
            derived_from: journal
                .header
                .redacted
                .as_ref()
                .map(|r| r.from_head.clone()),
            key: journal.key.clone(),
            sealed: journal.keyed,
            shredded: journal.tombstone.is_some(),
        }
    }

    fn json(&self) -> String {
        let text = |value: &Option<String>| {
            value
                .as_ref()
                .map_or_else(|| "null".to_string(), |v| format!("\"{v}\""))
        };
        match self {
            Verdict::Intact {
                records,
                events,
                head,
                complete,
                durable,
                ledger,
                in_doubt,
                resumptions,
                derived_from,
                key,
                sealed,
                shredded,
            } => format!(
                "{{\"intact\": true, \"records\": {records}, \"events\": {events}, \
                 \"complete\": {complete}, \"durable\": {durable}, \"ledger\": {ledger}, \
                 \"in_doubt\": {}, \"resumptions\": {resumptions}, \"derived_from\": {}, \
                 \"key\": {}, \"sealed\": {sealed}, \"shredded\": {shredded}, \
                 \"head\": \"{head}\"}}",
                in_doubt.map_or_else(|| "null".to_string(), |at| at.to_string()),
                text(derived_from),
                text(key),
            ),
            Verdict::Broken { record, rule } => {
                format!("{{\"intact\": false, \"record\": {record}, \"rule\": \"{rule}\"}}")
            }
        }
    }
}

/// One file of the corpus: its name, what it is, its bytes, and the verdict it must get.
struct Case {
    file: &'static str,
    about: &'static str,
    bytes: Vec<u8>,
    /// The verdict, for a broken file: an intact one's is what Weft's reader finds, and the
    /// corpus is what holds a second reader to it.
    broken: Option<(usize, Rule)>,
}

fn intact(file: &'static str, about: &'static str, text: &str) -> Case {
    Case {
        file,
        about,
        bytes: text.as_bytes().to_vec(),
        broken: None,
    }
}

fn broken(file: &'static str, about: &'static str, bytes: Vec<u8>, at: (usize, Rule)) -> Case {
    Case {
        file,
        about,
        bytes,
        broken: Some(at),
    }
}

/// Every case of the corpus, made again.
#[allow(clippy::too_many_lines)]
fn cases() -> Vec<Case> {
    let full = recorded(every_operation, &Ok(finished()));
    let failures = recorded_as(recording(), true, every_operation, &failed());
    let durable = durable();
    let in_doubt = durable_in_doubt();
    let resumed = durable_resumed();
    let ledger = ledger();
    let smallest = smallest();
    let base = recorded(durable_run, &Ok(finished()));

    let mut cases = vec![
        intact(
            "smallest.wyj",
            "The smallest whole journal: a run that touched nothing. Its source, its header, \
             what it printed, and its end.",
            &smallest,
        ),
        intact(
            "base.wyj",
            "A read and two acts: the journal most broken cases here are made from.",
            &base,
        ),
        intact(
            "every-operation.wyj",
            "Every operation answered, every header field set, and every part of provenance.",
            &full,
        ),
        intact(
            "every-failure.wyj",
            "Every operation the world can refuse refused, and a run that stopped with an \
             error.",
            &failures,
        ),
        intact(
            "durable.wyj",
            "A durable run: each act's intent before it.",
            &durable,
        ),
        intact(
            "durable-in-doubt.wyj",
            "A durable run killed while its last act was in flight: it ends with that act's \
             intent, and the act is in doubt.",
            &in_doubt,
        ),
        intact(
            "durable-resumed.wyj",
            "The run of durable-in-doubt.wyj, resumed: where it went on, the act made again, \
             and its end.",
            &resumed,
        ),
        intact(
            "preview.wyj",
            "A preview: its acts written down and not made, a wait not waited, and its own \
             write read back.",
            &preview(),
        ),
        intact(
            "ledger.wyl",
            "A ledger of every-operation.wyj's run: every payload by its hash, a secret as \
             `secret`, and no blob.",
            &ledger,
        ),
        intact(
            "process.wyj",
            "A process's journal, as a session records it: the SDK and its ceiling, a tool \
             call, and a citation.",
            &process(),
        ),
        intact(
            "redacted.wyj",
            "every-operation.wyj without the response header x-account-id: a derived \
             journal, naming the recording's head.",
            &redacted(&full),
        ),
        intact(
            "cut-short.wyj",
            "A recording that stops before the run finished: intact as far as it goes.",
            &lines_of(
                &full
                    .lines()
                    .take(full.lines().count() - 3)
                    .collect::<Vec<_>>(),
            ),
        ),
        intact(
            "crlf.wyj",
            "smallest.wyj with CRLF line ends: the same records, and the same head.",
            &smallest.replace('\n', "\r\n"),
        ),
        intact(
            "no-final-newline.wyj",
            "smallest.wyj without the LF after its last record: a verifier reads it whole.",
            smallest.trim_end_matches('\n'),
        ),
        intact(
            "unknown-field.wyj",
            "An event with a field the format does not name: ignored, though its link covers \
             it.",
            &rewritten(&base, record_with(&base, "\"op\":\"fs.read\""), |payload| {
                replaced(
                    payload,
                    "\"op\":\"fs.read\"",
                    "\"op\":\"fs.read\",\"note\":\"x\"",
                )
            }),
        ),
        intact(
            "rewritten.wyj",
            "smallest.wyj with its end's value changed and every link computed again: \
             intact, with another head. Only a head kept elsewhere tells a consistent \
             rewrite apart.",
            &rewritten(
                &smallest,
                record_with(&smallest, "\"kind\":\"end\""),
                |payload| replaced(payload, "\"hello\"", "\"goodbye\""),
            ),
        ),
    ];

    // Broken: the file's bytes, a line at a time.
    let lines: Vec<&str> = base.lines().collect();
    let read_at = record_with(&base, "\"op\":\"fs.read\"");
    let write_at = record_with(&base, "\"op\":\"fs.write\"");
    let mut changed = base.clone().into_bytes();
    let offset = base.find("issues.tsv").unwrap();
    changed[offset] = b'I';
    cases.push(broken(
        "changed-byte.wyj",
        "base.wyj with one byte of an event changed: its link no longer matches.",
        changed,
        (record_with(&base, "issues.tsv"), Rule::Link),
    ));
    let mut dropped = lines.clone();
    dropped.remove(read_at);
    cases.push(broken(
        "dropped-line.wyj",
        "base.wyj with an event's line taken out: the next record's link no longer follows.",
        lines_of(&dropped).into_bytes(),
        (read_at, Rule::Link),
    ));
    let mut torn = in_doubt.clone();
    let last = durable.lines().nth(in_doubt.lines().count()).unwrap();
    torn.push_str(&last[..last.len() / 2]);
    cases.push(broken(
        "torn-last-line.wyj",
        "durable-in-doubt.wyj with half of the next record: the line a killed run was \
         writing. A verifier finds it broken; a resumed run reads every record before it.",
        torn.into_bytes(),
        (in_doubt.lines().count(), Rule::Link),
    ));
    let mut not_text = base.clone().into_bytes();
    not_text[offset] = 0xFF;
    cases.push(broken(
        "not-utf8.wyj",
        "base.wyj with a byte that is not UTF-8.",
        not_text,
        (record_with(&base, "issues.tsv"), Rule::Utf8),
    ));
    cases.push(broken(
        "other-version.wyj",
        "A journal whose first line names a version this format is not.",
        base.replacen(MAGIC, "wyrd.journal.v1", 1).into_bytes(),
        (0, Rule::Format),
    ));
    let mut alone = lines.clone();
    alone[read_at] = &lines[read_at][..64];
    cases.push(broken(
        "link-alone.wyj",
        "base.wyj with a line that is a link and nothing more.",
        lines_of(&alone).into_bytes(),
        (read_at, Rule::Line),
    ));
    let mut blank = lines.clone();
    blank.insert(read_at, "");
    cases.push(broken(
        "blank-line.wyj",
        "base.wyj with a blank line between two records.",
        lines_of(&blank).into_bytes(),
        (read_at, Rule::Line),
    ));
    let mut short = lines.clone();
    let shortened = short[read_at][1..].to_string();
    short[read_at] = &shortened;
    cases.push(broken(
        "short-link.wyj",
        "base.wyj with a link one digit short.",
        lines_of(&short).into_bytes(),
        (read_at, Rule::LinkForm),
    ));
    let mut capitals = lines.clone();
    let upper = format!(
        "{}{}",
        capitals[read_at][..64].to_ascii_uppercase(),
        &capitals[read_at][64..]
    );
    capitals[read_at] = &upper;
    cases.push(broken(
        "capital-link.wyj",
        "base.wyj with a link in capitals: a link is compared as written, in lowercase.",
        lines_of(&capitals).into_bytes(),
        (read_at, Rule::Link),
    ));

    // Broken, with every link computed again: what only the rules catch.
    let blob_at = read_at - 1;
    assert!(payloads(&base)[blob_at - 1].starts_with("{\"kind\":\"blob\""));
    let blob_payloads = payloads(&base);
    let other_blob = blob_payloads
        .iter()
        .position(|payload| payload.contains("1 bug, 1 question"))
        .unwrap();
    let other_text = blob_text(&blob_payloads[other_blob]);
    cases.push(broken(
        "swapped-blob.wyj",
        "base.wyj with one blob's text swapped for another's, every link computed again: \
         the text no longer hashes to its name.",
        rewritten(&base, blob_at, |payload| {
            let text = blob_text(payload);
            replaced(
                payload,
                &serde_json::to_string(&text).unwrap(),
                &serde_json::to_string(&other_text).unwrap(),
            )
        })
        .into_bytes(),
        (blob_at, Rule::BlobHash),
    ));
    cases.push(broken(
        "not-json.wyj",
        "A record that is not JSON, linked.",
        rewritten(&base, read_at, |_| "{kind: event}".to_string()).into_bytes(),
        (read_at, Rule::Record),
    ));
    cases.push(broken(
        "unknown-kind.wyj",
        "A record of a kind the format does not name, linked.",
        rewritten(&base, read_at, |payload| {
            replaced(payload, "\"kind\":\"event\"", "\"kind\":\"note\"")
        })
        .into_bytes(),
        (read_at, Rule::Record),
    ));
    cases.push(broken(
        "missing-field.wyj",
        "An event with no `op`, linked.",
        rewritten(&base, read_at, |payload| {
            replaced(payload, "\"op\":\"fs.read\",", "")
        })
        .into_bytes(),
        (read_at, Rule::Record),
    ));
    cases.push(broken(
        "double-index.wyj",
        "An event whose index is written 0.0: a double, where an integer belongs.",
        rewritten(&base, read_at, |payload| {
            replaced(payload, "\"index\":0,", "\"index\":0.0,")
        })
        .into_bytes(),
        (read_at, Rule::Record),
    ));
    cases.push(broken(
        "repeated-field.wyj",
        "An event that names `index` twice, linked.",
        rewritten(&base, read_at, |payload| {
            replaced(payload, "\"index\":0,", "\"index\":0,\"index\":0,")
        })
        .into_bytes(),
        (read_at, Rule::Record),
    ));
    let mut after = payloads(&base);
    after.push(after[blob_at - 1].clone());
    cases.push(broken(
        "after-end.wyj",
        "base.wyj with a blob after its end, linked.",
        relinked(&after).into_bytes(),
        (after.len(), Rule::AfterEnd),
    ));
    let header_at = record_with(&base, "\"kind\":\"run\"");
    let mut early = payloads(&base);
    let header = early.remove(header_at - 1);
    early.push(header);
    cases.push(broken(
        "event-before-header.wyj",
        "base.wyj with its header moved to the end: its first event comes before it.",
        relinked(&early).into_bytes(),
        (read_at - 1, Rule::BeforeHeader),
    ));
    let mut doubt_first = payloads(&durable);
    let intent_at = record_with(&durable, "\"kind\":\"intent\",\"index\":1");
    let intent = doubt_first.remove(intent_at - 1);
    let durable_header = record_with(&durable, "\"kind\":\"run\"");
    doubt_first.insert(durable_header - 1, intent);
    cases.push(broken(
        "intent-before-header.wyj",
        "durable.wyj with an intent moved before its header.",
        relinked(&doubt_first).into_bytes(),
        (durable_header, Rule::BeforeHeader),
    ));
    let mut twice = payloads(&base);
    twice.insert(header_at, twice[header_at - 1].clone());
    cases.push(broken(
        "second-header.wyj",
        "base.wyj with its header written twice.",
        relinked(&twice).into_bytes(),
        (header_at + 1, Rule::SecondHeader),
    ));
    let ledger_header = record_with(&ledger, "\"kind\":\"run\"");
    let mut kept = payloads(&ledger);
    kept.insert(ledger_header, payloads(&base)[0].clone());
    cases.push(broken(
        "ledger-blob.wyl",
        "ledger.wyl with a blob after its header.",
        relinked(&kept).into_bytes(),
        (ledger_header + 1, Rule::LedgerBlob),
    ));
    let mut first_blob = payloads(&ledger);
    first_blob.insert(0, payloads(&base)[0].clone());
    cases.push(broken(
        "ledger-header-after-blob.wyl",
        "ledger.wyl with a blob before its header.",
        relinked(&first_blob).into_bytes(),
        (ledger_header + 1, Rule::LedgerBlob),
    ));
    let mut missing = payloads(&base);
    missing.remove(blob_at - 1);
    cases.push(broken(
        "missing-blob.wyj",
        "base.wyj without the blob an event's answer refers to, linked.",
        relinked(&missing).into_bytes(),
        (read_at - 1, Rule::MissingBlob),
    ));
    let mut skipped = payloads(&base);
    skipped.remove(read_at - 1);
    cases.push(broken(
        "event-skipped.wyj",
        "base.wyj without an event, linked: the next event's index is one too many.",
        relinked(&skipped).into_bytes(),
        (write_at - 1, Rule::EventIndex),
    ));
    let durable_write = record_with(&durable, "{\"kind\":\"event\",\"index\":1,");
    cases.push(broken(
        "intent-mismatch.wyj",
        "durable.wyj with an intent for one file and the act made on another, linked.",
        rewritten(&durable, intent_at, |payload| {
            replaced(payload, "/work/out/report.txt", "/work/out/other.txt")
        })
        .into_bytes(),
        (durable_write, Rule::IntentMismatch),
    ));
    let mut no_intent = payloads(&durable);
    no_intent.remove(intent_at - 1);
    cases.push(broken(
        "act-without-intent.wyj",
        "durable.wyj without the intent before an act, linked.",
        relinked(&no_intent).into_bytes(),
        (durable_write - 1, Rule::NoIntent),
    ));
    cases.push(broken(
        "not-durable.wyj",
        "durable.wyj with `durable` taken out of its header, linked: its intents are out of \
         place.",
        rewritten(&durable, durable_header, |payload| {
            replaced(payload, ",\"durable\":true", "")
        })
        .into_bytes(),
        (intent_at, Rule::NotDurable),
    ));
    let mut pending = payloads(&durable);
    pending.insert(intent_at, pending[intent_at - 1].clone());
    cases.push(broken(
        "intent-pending.wyj",
        "durable.wyj with an intent written twice: the second intends an act before the \
         first was made.",
        relinked(&pending).into_bytes(),
        (intent_at + 1, Rule::IntentPending),
    ));
    cases.push(broken(
        "intent-index.wyj",
        "durable.wyj with an intent for an event other than the next.",
        rewritten(&durable, intent_at, |payload| {
            replaced(payload, "\"index\":1,", "\"index\":2,")
        })
        .into_bytes(),
        (intent_at, Rule::IntentIndex),
    ));
    let resumed_at = record_with(&resumed, "\"kind\":\"resumed\"");
    cases.push(broken(
        "resumed-index.wyj",
        "durable-resumed.wyj resuming at an event other than the next.",
        rewritten(&resumed, resumed_at, |payload| {
            replaced(payload, "\"at_event\":2,", "\"at_event\":1,")
        })
        .into_bytes(),
        (resumed_at, Rule::ResumedIndex),
    ));
    let end_at = record_with(&base, "\"kind\":\"end\"");
    cases.push(broken(
        "end-count.wyj",
        "base.wyj with an end that counts one event too many.",
        rewritten(&base, end_at, |payload| {
            replaced(payload, "\"events\":3,", "\"events\":4,")
        })
        .into_bytes(),
        (end_at, Rule::EndCount),
    ));
    let mut ended = payloads(&in_doubt);
    let tail = payloads(&durable);
    let output = tail[tail.len() - 2].clone();
    let end = replaced(&tail[tail.len() - 1], "\"events\":3,", "\"events\":2,");
    ended.push(output);
    ended.push(end);
    cases.push(broken(
        "end-in-doubt.wyj",
        "durable-in-doubt.wyj with an end: the run is said to have finished while an act it \
         intended was never made.",
        relinked(&ended).into_bytes(),
        (ended.len(), Rule::EndInDoubt),
    ));
    cases.push(broken(
        "no-header.wyj",
        "Blobs, and no header.",
        relinked(&payloads(&base)[..header_at - 1]).into_bytes(),
        (header_at, Rule::NoHeader),
    ));
    cases.extend(sealed_cases(&base, &durable, &smallest));
    cases
}

/// The records of `text` of one kind, counting from 1.
fn records_of_kind(text: &str, kind: &str) -> Vec<usize> {
    let opening = format!("{{\"kind\":\"{kind}\"");
    payloads(text)
        .iter()
        .enumerate()
        .filter(|(_, payload)| payload.starts_with(&opening))
        .map(|(at, _)| at + 1)
        .collect()
}

/// The one event of `text` that is the operation `op`: its record, and the event.
fn event_of(text: &str, op: &str) -> (usize, Event) {
    let at = record_with(text, &format!("\"op\":\"{op}\""));
    match serde_json::from_str(&payloads(text)[at - 1]).unwrap() {
        Record::Event(event) => (at, event),
        other => panic!("not an event: {other:?}"),
    }
}

/// A sealed payload's record, as read.
fn sealed_record(payload: &str) -> Sealed {
    match serde_json::from_str(payload).unwrap() {
        Record::Sealed(sealed) => sealed,
        other => panic!("not a sealed payload: {other:?}"),
    }
}

/// The base64 alphabet (RFC 4648 section 4), in order.
const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Padded base64 with a bit set past its last byte: the same bytes to a decoder that
/// ignores those bits, and not what a sealed payload writes.
fn with_a_trailing_bit(text: &str) -> String {
    let at = text.find('=').expect("a padded text") - 1;
    let mut bytes = text.as_bytes().to_vec();
    let digit = BASE64.iter().position(|c| *c == bytes[at]).unwrap();
    bytes[at] = BASE64[digit + 1];
    String::from_utf8(bytes).unwrap()
}

/// The cases of sealing and erasure (M35): a run that handled labeled data as Weft
/// records it now, its key destroyed, and each rule of sealing broken.
#[allow(clippy::too_many_lines)]
fn sealed_cases(base: &str, durable: &str, smallest: &str) -> Vec<Case> {
    let sealed = sealed_as(recording(), every_operation);
    let ledger = sealed_ledger();
    let sealed_durable = sealed_durable();
    let stopped = stopped_in_flight(&sealed_durable);
    let gone = shredded(&sealed);
    let all = payloads(&sealed);
    let seals = records_of_kind(&sealed, "sealed");
    let (first, second) = (
        sealed_record(&all[seals[0] - 1]),
        sealed_record(&all[seals[1] - 1]),
    );

    let mut cases = vec![
        intact(
            "sealed.wyj",
            "every-operation.wyj's run as Weft records it now: each payload that carries a \
             label kept sealed, under a key the journal names by its id, and referred to by a \
             keyed name. What carried no label is a blob, as before.",
            &sealed,
        ),
        intact(
            "sealed.wyl",
            "The ledger of sealed.wyj's run: the same key, the same keyed names, and no \
             payload.",
            &ledger,
        ),
        intact(
            "sealed-durable.wyj",
            "A sealed durable run: an intent names what its act will send by the keyed name \
             its event will.",
            &sealed_durable,
        ),
        intact(
            "sealed-in-doubt.wyj",
            "sealed-durable.wyj killed while its last act was in flight: its last intent \
             names a sealed payload that no record holds yet.",
            &stopped,
        ),
        intact(
            "sealed-resumed.wyj",
            "The run of sealed-in-doubt.wyj, resumed with its key: what it went on to record \
             is sealed under the same one.",
            &sealed_resumed(),
        ),
        intact(
            "sealed-redacted.wyj",
            "sealed.wyj derived without the response header x-account-id: every sealed \
             payload is copied as it is, and a response whose headers are sealed keeps them \
             whole.",
            &redacted(&sealed),
        ),
        intact(
            "sealed-rewritten.wyj",
            "sealed.wyj with one sealed payload's text swapped for another's, every link \
             computed again: intact, since a verdict takes no key. A reader with the key \
             finds that the payload does not open.",
            &rewritten(&sealed, seals[0], |payload| {
                replaced(payload, &first.text, &second.text)
            }),
        ),
        intact(
            "shredded.wyj",
            "sealed.wyj after its key was destroyed: the same records, and a tombstone after \
             the end.",
            &gone,
        ),
        intact(
            "shredded.wyl",
            "sealed.wyl after the key was destroyed: the same records, and a tombstone.",
            &shredded(&ledger),
        ),
        intact(
            "shredded-in-doubt.wyj",
            "sealed-in-doubt.wyj after its key was destroyed: the tombstone is its last \
             record, with no end before it, and the act is still in doubt.",
            &shredded(&stopped),
        ),
    ];

    // No key named before what needs one.
    let key_at = record_with(&sealed, "\"kind\":\"key\"");
    let mut unnamed = all.clone();
    unnamed.remove(key_at - 1);
    assert!(unnamed[key_at - 1].starts_with("{\"kind\":\"sealed\""));
    cases.push(broken(
        "sealed-without-key.wyj",
        "sealed.wyj without its key record: its first sealed payload has no key named \
         before it.",
        relinked(&unnamed).into_bytes(),
        (key_at, Rule::NoKey),
    ));
    let ledger_key = record_with(&ledger, "\"kind\":\"key\"");
    let mut unnamed = payloads(&ledger);
    unnamed.remove(ledger_key - 1);
    assert!(unnamed[ledger_key - 1].starts_with("{\"kind\":\"event\""));
    cases.push(broken(
        "keyed-without-key.wyl",
        "sealed.wyl without its key record: an event names a payload by a keyed name with \
         no key named before it.",
        relinked(&unnamed).into_bytes(),
        (ledger_key, Rule::NoKey),
    ));
    let mut marked = payloads(smallest);
    marked.push(payload_of(&Record::Tombstone(Tombstone {
        payloads: 0,
        labels: Vec::new(),
        ..tombstone_of(&sealed)
    })));
    cases.push(broken(
        "tombstone-without-key.wyj",
        "smallest.wyj with a tombstone: the file names no key to have been destroyed.",
        relinked(&marked).into_bytes(),
        (marked.len(), Rule::NoKey),
    ));
    let written = "1 bug, 1 question\n";
    let intent_at = record_with(durable, "\"kind\":\"intent\",\"index\":1");
    cases.push(broken(
        "intent-without-key.wyj",
        "durable.wyj with an intent that names what it will write by a keyed name: no key \
         is named before it.",
        rewritten(durable, intent_at, |payload| {
            replaced(
                payload,
                &weft_journal::blob_hash(written),
                &sealer().name(written),
            )
        })
        .into_bytes(),
        (intent_at, Rule::NoKey),
    ));
    let smallest_end = record_with(smallest, "\"kind\":\"end\"");
    cases.push(broken(
        "end-without-key.wyj",
        "smallest.wyj with an end that names what the run printed by a keyed name: no key \
         is named before it.",
        rewritten(smallest, smallest_end, |payload| {
            replaced(
                payload,
                &weft_journal::blob_hash("[]"),
                &sealer().name("[]"),
            )
        })
        .into_bytes(),
        (smallest_end, Rule::NoKey),
    ));

    // The key record itself.
    let mut twice = all.clone();
    twice.insert(key_at, twice[key_at - 1].clone());
    cases.push(broken(
        "second-key.wyj",
        "sealed.wyj with its key record written twice.",
        relinked(&twice).into_bytes(),
        (key_at + 1, Rule::SecondKey),
    ));
    let id = sealer().key().id();
    assert_ne!(id, id.to_ascii_uppercase());
    cases.push(broken(
        "key-id-in-capitals.wyj",
        "sealed.wyj with its key's id in capitals: an id is 32 lowercase hexadecimal \
         digits.",
        rewritten(&sealed, key_at, |payload| {
            replaced(payload, &id, &id.to_ascii_uppercase())
        })
        .into_bytes(),
        (key_at, Rule::SealForm),
    ));
    let header_at = record_with(&sealed, "\"kind\":\"run\"");
    let mut early = all.clone();
    let key = early.remove(key_at - 1);
    early.insert(header_at - 1, key);
    cases.push(broken(
        "key-before-header.wyj",
        "sealed.wyj with its key record moved before its header.",
        relinked(&early).into_bytes(),
        (header_at, Rule::BeforeHeader),
    ));
    let read_at = record_with(base, "\"op\":\"fs.read\"");
    let mut late = payloads(base);
    late.insert(read_at, all[key_at - 1].clone());
    cases.push(broken(
        "key-after-clear.wyj",
        "base.wyj, recorded before payloads were sealed, with a key record after its first \
         event: that event keeps a payload that carries a label in the clear, and a file \
         seals all of them or none.",
        relinked(&late).into_bytes(),
        (read_at + 1, Rule::Unsealed),
    ));

    // A sealed payload's form. What it holds is not checked: that takes the key.
    cases.push(broken(
        "sealed-name-short.wyj",
        "sealed.wyj with a sealed payload's name one digit short.",
        rewritten(&sealed, seals[0], |payload| {
            replaced(payload, &first.hash, &first.hash[..first.hash.len() - 1])
        })
        .into_bytes(),
        (seals[0], Rule::SealForm),
    ));
    cases.push(broken(
        "sealed-text-short.wyj",
        "sealed.wyj with a sealed payload holding 3 bytes: less than the 16 of a tag.",
        rewritten(&sealed, seals[0], |payload| {
            replaced(payload, &first.text, "AAAA")
        })
        .into_bytes(),
        (seals[0], Rule::SealForm),
    ));
    cases.push(broken(
        "sealed-text-not-base64.wyj",
        "sealed.wyj with a character outside base64's alphabet in a sealed payload.",
        rewritten(&sealed, seals[0], |payload| {
            replaced(payload, &first.text, &format!("*{}", &first.text[1..]))
        })
        .into_bytes(),
        (seals[0], Rule::SealForm),
    ));
    let padded = seals
        .iter()
        .map(|at| (*at, sealed_record(&all[at - 1])))
        .find(|(_, sealed)| sealed.text.ends_with('='))
        .expect("a sealed payload whose base64 is padded");
    cases.push(broken(
        "sealed-text-trailing-bit.wyj",
        "sealed.wyj with a bit set past the last byte of a sealed payload's base64: a \
         lenient decoder reads the same bytes, and the format writes one text for them.",
        rewritten(&sealed, padded.0, |payload| {
            replaced(
                payload,
                &padded.1.text,
                &with_a_trailing_bit(&padded.1.text),
            )
        })
        .into_bytes(),
        (padded.0, Rule::SealForm),
    ));
    let mut unheld = all.clone();
    unheld.remove(seals[0] - 1);
    assert!(unheld[seals[0] - 1].contains(&first.hash));
    cases.push(broken(
        "missing-sealed.wyj",
        "sealed.wyj without a sealed payload an event refers to, linked.",
        relinked(&unheld).into_bytes(),
        (seals[0], Rule::MissingBlob),
    ));
    let mut kept = payloads(&ledger);
    kept.insert(ledger_key, all[seals[0] - 1].clone());
    cases.push(broken(
        "sealed-in-ledger.wyl",
        "sealed.wyl with a sealed payload after its key record: a ledger keeps no payload.",
        relinked(&kept).into_bytes(),
        (ledger_key + 1, Rule::LedgerBlob),
    ));

    // A payload that carries a label, in the clear beside a key.
    let source = weft_journal::blob_hash(SOURCE);
    let (read_at, read) = event_of(&sealed, "fs.read");
    let read_name = read.result["ok"].as_str().unwrap().to_string();
    cases.push(broken(
        "unsealed-answer.wyj",
        "sealed.wyj with a read's answer, which carried a label, referred to as a blob: by \
         a hash anyone can compute.",
        rewritten(&sealed, read_at, |payload| {
            replaced(payload, &read_name, &source)
        })
        .into_bytes(),
        (read_at, Rule::Unsealed),
    ));
    let (list_at, list) = event_of(&sealed, "fs.list");
    let list_name = list.result["ok"].as_str().unwrap().to_string();
    cases.push(broken(
        "unsealed-listing.wyj",
        "sealed.wyj with a listing's names, which carried a label, written in its event.",
        rewritten(&sealed, list_at, |payload| {
            replaced(
                payload,
                &format!("\"{list_name}\""),
                "[\"1.txt\",\"2.txt\"]",
            )
        })
        .into_bytes(),
        (list_at, Rule::Unsealed),
    ));
    let end_at = record_with(&sealed, "\"kind\":\"end\"");
    let end = match serde_json::from_str(&all[end_at - 1]).unwrap() {
        Record::End(end) => end,
        other => panic!("not an end: {other:?}"),
    };
    cases.push(broken(
        "unsealed-output.wyj",
        "sealed.wyj with what the run printed referred to as a blob: a file that names a \
         key seals its end.",
        rewritten(&sealed, end_at, |payload| {
            replaced(payload, &end.output, &source)
        })
        .into_bytes(),
        (end_at, Rule::Unsealed),
    ));
    let value_name = end.value.as_ref().and_then(Json::as_str).unwrap();
    cases.push(broken(
        "unsealed-value.wyj",
        "sealed.wyj with what the run returned written in its end.",
        rewritten(&sealed, end_at, |payload| {
            replaced(
                payload,
                &format!("\"{value_name}\""),
                "{\"kind\":\"str\",\"value\":\"1 bug, 1 question\"}",
            )
        })
        .into_bytes(),
        (end_at, Rule::Unsealed),
    ));
    let (ledger_read_at, ledger_read) = event_of(&ledger, "fs.read");
    let ledger_read_name = ledger_read.result["ok"].as_str().unwrap().to_string();
    assert_eq!(ledger_read_name, read_name, "one name in both records");
    cases.push(broken(
        "unsealed-answer.wyl",
        "sealed.wyl with a read's answer, which carried a label, named by a hash anyone can \
         compute.",
        rewritten(&ledger, ledger_read_at, |payload| {
            replaced(payload, &ledger_read_name, &source)
        })
        .into_bytes(),
        (ledger_read_at, Rule::Unsealed),
    ));

    // The tombstone.
    let other_key = Key::from_bytes([KEY_BYTE + 1; 32]).id();
    let tombstone_at = record_with(&gone, "\"kind\":\"tombstone\"");
    cases.push(broken(
        "tombstone-of-another-key.wyj",
        "shredded.wyj with a tombstone for a key that is not the file's.",
        rewritten(&gone, tombstone_at, |payload| {
            replaced(payload, &id, &other_key)
        })
        .into_bytes(),
        (tombstone_at, Rule::TombstoneKey),
    ));
    let mut after = payloads(&gone);
    after.push(after[tombstone_at - 1].clone());
    cases.push(broken(
        "after-tombstone.wyj",
        "shredded.wyj with a record after its tombstone: nothing is written once a key is \
         destroyed.",
        relinked(&after).into_bytes(),
        (after.len(), Rule::AfterTombstone),
    ));
    cases
}

/// `seal.json`: the corpus's key, what is derived from it, and payloads sealed under it.
fn seal_answers() -> String {
    let sealer = sealer();
    let key = [KEY_BYTE; 32];
    let hex = |bytes: &[u8]| {
        bytes.iter().fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
    };
    let quoted = |text: &str| serde_json::to_string(text).unwrap();
    let contexts = [
        ("id", "wyrd.journal.v0 key id"),
        ("name", "wyrd.journal.v0 payload name"),
        ("seal", "wyrd.journal.v0 payload seal"),
    ];
    let mut out = String::from("{\n");
    let _ = writeln!(
        out,
        "  \"about\": \"Sealing known answers (section 18 of the specification): a key, what \
         is derived from it, and payloads sealed under it. The key is published, and every \
         sealed case here is under it: nothing real is ever recorded under it\","
    );
    let _ = writeln!(out, "  \"key\": \"{}\",", hex(&key));
    let _ = writeln!(
        out,
        "  \"key_file\": {},",
        quoted(&format!("wyrd.key.v0 {}\n", hex(&key)))
    );
    let _ = writeln!(out, "  \"id\": \"{}\",", sealer.key().id());
    out.push_str("  \"derived\": [\n");
    for (at, (name, context)) in contexts.iter().enumerate() {
        let comma = if at + 1 == contexts.len() { "" } else { "," };
        let _ = writeln!(
            out,
            "    {{\"name\": \"{name}\", \"context\": \"{context}\", \"bytes\": \"{}\"}}{comma}",
            hex(&blake3::derive_key(context, &key))
        );
    }
    // The keyed hash past one block and past one chunk, where a payload's name is the
    // root of a tree: under the naming key, of an input whose byte i is i mod 251.
    out.push_str("  ],\n  \"keyed\": [\n");
    let naming = blake3::derive_key(contexts[1].1, &key);
    let lengths = [0_usize, 1, 64, 65, 1023, 1024, 1025, 2049, 5121];
    for (at, length) in lengths.iter().enumerate() {
        let comma = if at + 1 == lengths.len() { "" } else { "," };
        let input: Vec<u8> = (0..*length)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let _ = writeln!(
            out,
            "    {{\"length\": {length}, \"hash\": \"{}\"}}{comma}",
            blake3::keyed_hash(&naming, &input).to_hex()
        );
    }
    out.push_str("  ],\n  \"payloads\": [\n");
    let texts = [
        "",
        "a",
        "alice@example.com",
        "[\"1.txt\",\"2.txt\"]",
        "id\ttitle\n1\tcrash on start: naïve café ✓\n2\thow do I log in?\n",
    ];
    for (at, text) in texts.iter().enumerate() {
        let comma = if at + 1 == texts.len() { "" } else { "," };
        let (name, kept) = sealer.seal(text);
        let _ = writeln!(
            out,
            "    {{\"text\": {}, \"name\": \"{name}\", \"sealed\": \"{kept}\"}}{comma}",
            quoted(text)
        );
    }
    out.push_str("  ]\n}\n");
    out
}

/// A blob payload's text.
fn blob_text(payload: &str) -> String {
    match serde_json::from_str(payload).unwrap() {
        Record::Blob(blob) => blob.text,
        other => panic!("not a blob: {other:?}"),
    }
}

/// The lengths BLAKE3's own test vectors take, and a block's edges.
const BLAKE3_LENGTHS: [usize; 25] = [
    0, 1, 63, 64, 65, 1023, 1024, 1025, 2048, 2049, 3072, 3073, 4096, 4097, 5120, 5121, 6144, 6145,
    7168, 7169, 8192, 8193, 16384, 31744, 102_400,
];

/// `blake3.json`: the hash of each length of input, its byte `i` being `i % 251`.
fn blake3_answers() -> String {
    let mut out = String::from(
        "{\n  \"about\": \"BLAKE3 known answers: the default hash, 32 bytes, of an input whose \
         byte i is i mod 251, for each length\",\n  \"cases\": [\n",
    );
    for (at, length) in BLAKE3_LENGTHS.iter().enumerate() {
        let input: Vec<u8> = (0..*length)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let comma = if at + 1 == BLAKE3_LENGTHS.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            out,
            "    {{\"length\": {length}, \"hash\": \"{}\"}}{comma}",
            blake3::hash(&input).to_hex()
        );
    }
    out.push_str("  ]\n}\n");
    out
}

/// `verdicts.json`: each case's file, what it is, and its verdict.
fn verdicts(cases: &[Case], found: &[Verdict]) -> String {
    let mut out = String::from("{\n  \"format\": \"wyrd.journal.v0\",\n  \"cases\": [\n");
    for (at, (case, verdict)) in cases.iter().zip(found).enumerate() {
        let comma = if at + 1 == cases.len() { "" } else { "," };
        let _ = write!(
            out,
            "    {{\n      \"file\": \"{}\",\n      \"about\": {},\n      \"verdict\": {}\n    \
             }}{comma}\n",
            case.file,
            serde_json::to_string(case.about).unwrap(),
            verdict.json()
        );
    }
    out.push_str("  ]\n}\n");
    out
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/journal")
}

fn spec_text() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/spec/journal.md"))
        .unwrap()
}

/// Every case's verdict from Weft's reader, held to the one the case must get.
fn verdicts_found(cases: &[Case]) -> Vec<Verdict> {
    cases
        .iter()
        .map(|case| {
            let found = match read_bytes(&case.bytes) {
                Ok(journal) => Verdict::of(&journal),
                Err(broken) => Verdict::Broken {
                    record: broken.record,
                    rule: broken.rule,
                },
            };
            if let Some((record, rule)) = case.broken {
                assert_eq!(
                    found,
                    Verdict::Broken { record, rule },
                    "{}: {:?}",
                    case.file,
                    read_bytes(&case.bytes).err()
                );
            } else {
                assert!(
                    matches!(found, Verdict::Intact { .. }),
                    "{}: {:?}",
                    case.file,
                    read_bytes(&case.bytes).err()
                );
            }
            found
        })
        .collect()
}

#[test]
fn the_corpus_is_what_weft_writes_and_every_verdict_is_weft_s() {
    let cases = cases();
    let found = verdicts_found(&cases);
    let mut files: BTreeMap<String, Vec<u8>> = cases
        .iter()
        .map(|case| (case.file.to_string(), case.bytes.clone()))
        .collect();
    files.insert(
        "verdicts.json".to_string(),
        verdicts(&cases, &found).into_bytes(),
    );
    files.insert("blake3.json".to_string(), blake3_answers().into_bytes());
    files.insert("seal.json".to_string(), seal_answers().into_bytes());
    assert_eq!(files.len(), cases.len() + 3, "two cases share a file name");

    let dir = corpus_dir();
    let on_disk: BTreeSet<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name != "README.md")
                .collect()
        })
        .unwrap_or_default();
    if std::env::var_os("WYRD_BLESS").is_some() {
        fs::create_dir_all(&dir).unwrap();
        for stale in on_disk.iter().filter(|name| !files.contains_key(*name)) {
            fs::remove_file(dir.join(stale)).unwrap();
        }
        for (name, bytes) in &files {
            fs::write(dir.join(name), bytes).unwrap();
        }
        return;
    }
    let made: BTreeSet<String> = files.keys().cloned().collect();
    assert_eq!(
        on_disk, made,
        "the corpus's files are not the cases made here: WYRD_BLESS=1 makes them anew"
    );
    for (name, bytes) in &files {
        let kept = fs::read(dir.join(name)).unwrap();
        assert!(
            kept == *bytes,
            "conformance/journal/{name} is not what Weft writes now: if the format changed \
             on purpose, change docs/spec/journal.md with it, and make the corpus anew with \
             WYRD_BLESS=1"
        );
    }
}

#[test]
fn every_rule_is_broken_by_a_case_and_named_in_the_specification() {
    let cases = cases();
    let broken: BTreeSet<&str> = cases
        .iter()
        .filter_map(|case| case.broken.map(|(_, rule)| rule.name()))
        .collect();
    for rule in Rule::ALL {
        assert!(broken.contains(rule.name()), "no case breaks `{rule}`");
    }
    let named: Vec<String> = table(&spec_text(), "rules")
        .iter()
        .map(|row| ticked(&row[0])[0].clone())
        .collect();
    let ours: Vec<String> = Rule::ALL
        .iter()
        .map(|rule| rule.name().to_string())
        .collect();
    assert_eq!(named, ours, "the specification's rules, in order");
    // The corpus's documentation names every file.
    let readme = fs::read_to_string(corpus_dir().join("README.md")).unwrap();
    assert!(readme.contains("verdicts.json") && readme.contains("blake3.json"));
    assert!(readme.contains("seal.json"));
}

#[test]
fn a_sealed_case_opens_under_the_published_key_and_a_swapped_payload_does_not() {
    let (mut opened, mut payloads) = (0, 0);
    for case in cases().iter().filter(|case| case.broken.is_none()) {
        let mut journal = read_bytes(&case.bytes).expect("an intact case reads");
        if journal.key.is_none() {
            continue;
        }
        // A verdict took no key. With it, every sealed payload is decrypted and held to
        // its name, and the one case whose payload was swapped is found out.
        let held = journal.open(&sealer());
        if case.file == "sealed-rewritten.wyj" {
            let why = held.expect_err("a swapped payload does not open");
            assert!(why.contains("does not open under the key"), "{why}");
            continue;
        }
        let count = held.unwrap_or_else(|why| panic!("{}: {why}", case.file));
        assert_eq!(count, journal.sealed.len(), "{}", case.file);
        // A ledger holds no payload to open; a journal holds each one it names.
        if journal.header.ledger {
            assert_eq!(count, 0, "{}", case.file);
        } else {
            assert!(count > 0, "{}", case.file);
        }
        opened += 1;
        payloads += count;
    }
    assert_eq!(opened, 9, "the sealed cases that open");
    assert!(payloads > 20, "{payloads}");
}

#[test]
fn a_case_from_before_sealing_names_no_key_and_keeps_its_labeled_payloads_in_the_clear() {
    let cases = cases();
    let of = |file: &str| {
        let case = cases.iter().find(|case| case.file == file).expect(file);
        read_bytes(&case.bytes).expect("intact")
    };
    for file in [
        "base.wyj",
        "every-operation.wyj",
        "durable.wyj",
        "durable-resumed.wyj",
        "preview.wyj",
        "ledger.wyl",
    ] {
        let journal = of(file);
        assert_eq!(journal.key, None, "{file}");
        assert!(journal.sealed.is_empty() && journal.keyed == 0, "{file}");
        // Its events carry labels, and their payloads are named by a hash anyone can
        // compute: what a file with a key never holds.
        assert!(journal.in_the_clear().is_some(), "{file}");
    }
    // The sealed form of the same run keeps none in the clear.
    for file in ["sealed.wyj", "sealed.wyl", "sealed-resumed.wyj"] {
        let journal = of(file);
        assert!(journal.key.is_some(), "{file}");
        assert_eq!(journal.in_the_clear(), None, "{file}");
    }
    // And nothing of what it sealed is in its bytes: neither the text of what was read,
    // nor the report written, nor the run's value.
    let sealed = cases.iter().find(|case| case.file == "sealed.wyj").unwrap();
    let text = String::from_utf8(sealed.bytes.clone()).unwrap();
    for hidden in [
        "crash on start: na",
        "1 bug, 1 question",
        "labelled 1 issue",
    ] {
        assert!(!text.contains(hidden), "sealed.wyj holds `{hidden}`");
    }
    let plain = cases
        .iter()
        .find(|case| case.file == "every-operation.wyj")
        .unwrap();
    let text = String::from_utf8(plain.bytes.clone()).unwrap();
    assert!(text.contains("1 bug, 1 question"));
}

// --- The specification, held to what Weft writes -------------------------------------------

/// The rows of the specification's table `name`: the table after the comment naming it,
/// without its heading and rule rows.
fn table(spec: &str, name: &str) -> Vec<Vec<String>> {
    let marker = format!("<!-- table: {name} -->");
    let rows: Vec<Vec<String>> = spec
        .lines()
        .skip_while(|line| line.trim() != marker)
        .skip(1)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            line.trim()
                .trim_matches('|')
                .split('|')
                .map(|cell| cell.trim().to_string())
                .collect()
        })
        .collect();
    assert!(rows.len() > 2, "the specification has no table `{name}`");
    rows[2..].to_vec()
}

/// The names in backticks in a table's cell.
fn ticked(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// A table's fields: each name, with its type.
fn fields(spec: &str, name: &str) -> BTreeMap<String, String> {
    table(spec, &format!("fields {name}"))
        .iter()
        .map(|row| (ticked(&row[0])[0].clone(), ticked(&row[1])[0].clone()))
        .collect()
}

/// What the specification names: kinds, each table's fields with their types, and each
/// operation's arguments and object answer.
struct Named {
    kinds: BTreeSet<String>,
    tables: BTreeMap<String, BTreeMap<String, String>>,
    ops: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>,
}

impl Named {
    fn read() -> Named {
        let spec = spec_text();
        let kinds: BTreeSet<String> = table(&spec, "kinds")
            .iter()
            .map(|row| ticked(&row[0])[0].clone())
            .collect();
        let mut tables = BTreeMap::new();
        for line in spec.lines() {
            if let Some(name) = line
                .trim()
                .strip_prefix("<!-- table: fields ")
                .and_then(|rest| rest.strip_suffix(" -->"))
            {
                tables.insert(name.to_string(), fields(&spec, name));
            }
        }
        let ops = table(&spec, "ops")
            .iter()
            .map(|row| {
                let names = |cell: &str| ticked(cell).into_iter().collect::<BTreeSet<_>>();
                (ticked(&row[0])[0].clone(), (names(&row[1]), names(&row[2])))
            })
            .collect();
        Named { kinds, tables, ops }
    }
}

/// Everything the records of `text` hold, by where: `kind`s, `table.field`s, `op`s, and
/// `op args.name` and `op ok.name`. Fails on anything the specification does not name.
fn walk(named: &Named, file: &str, text: &str, seen: &mut BTreeSet<String>) {
    for payload in payloads(text) {
        let record: Json = serde_json::from_str(&payload).unwrap();
        let kind = record["kind"].as_str().unwrap().to_string();
        assert!(
            named.kinds.contains(&kind),
            "{file}: the specification names no record kind `{kind}`"
        );
        seen.insert(kind.clone());
        walk_object(named, file, &kind, &record, seen);
        if kind == "event" {
            let op = record["op"].as_str().unwrap();
            let Some((args, ok)) = named.ops.get(op) else {
                panic!("{file}: the specification names no operation `{op}`");
            };
            seen.insert(format!("op {op}"));
            for name in record["args"].as_object().unwrap().keys() {
                assert!(
                    args.contains(name),
                    "{file}: the specification names no argument `{name}` of `{op}`"
                );
                seen.insert(format!("{op} args.{name}"));
            }
            let result = record["result"].as_object().unwrap();
            assert!(result.keys().all(|name| name == "ok" || name == "err"));
            if let Some(answer) = result.get("ok").and_then(Json::as_object) {
                for name in answer.keys() {
                    assert!(
                        ok.contains(name),
                        "{file}: the specification names no answer `{name}` of `{op}`"
                    );
                    seen.insert(format!("{op} ok.{name}"));
                }
            }
        }
    }
}

fn walk_object(named: &Named, file: &str, table: &str, value: &Json, seen: &mut BTreeSet<String>) {
    let Some(fields) = named.tables.get(table) else {
        panic!("{file}: the specification has no table of `{table}`'s fields");
    };
    for (name, inner) in value.as_object().unwrap() {
        // A record's `kind` says which table it is; it is not one of the table's fields.
        if name == "kind" && named.kinds.contains(table) {
            continue;
        }
        let Some(kind) = fields.get(name) else {
            panic!("{file}: the specification names no field `{name}` of `{table}`");
        };
        let nested = format!("{table}.{name}");
        seen.insert(nested.clone());
        if kind.starts_with("object") && !inner.is_null() {
            walk_object(named, file, &nested, inner, seen);
        } else if kind == "list of object" {
            for item in inner.as_array().unwrap() {
                walk_object(named, file, &nested, item, seen);
            }
        }
    }
}

#[test]
fn the_specification_names_every_record_field_and_operation_weft_writes() {
    let named = Named::read();
    // Everything the corpus's journals hold: each was written by Weft, and drives every
    // operation a host answers through every kind of writer.
    let mut corpus = BTreeSet::new();
    for case in cases().iter().filter(|case| case.broken.is_none()) {
        if case.file == "unknown-field.wyj" {
            continue; // made to hold a field the format does not name
        }
        let text = String::from_utf8(case.bytes.clone())
            .unwrap()
            .replace('\r', "");
        walk(&named, case.file, &text, &mut corpus);
    }
    // One record of each kind with every field it has set: a field added to one is named
    // in the specification, or fails here.
    walk(
        &named,
        "every field",
        &chained(&full_records()),
        &mut BTreeSet::new(),
    );

    // And the corpus holds everything the specification names.
    let mut wanted: BTreeSet<String> = named.kinds.clone();
    for (table, fields) in &named.tables {
        wanted.extend(fields.keys().map(|field| format!("{table}.{field}")));
    }
    for (op, (args, ok)) in &named.ops {
        wanted.insert(format!("op {op}"));
        wanted.extend(args.iter().map(|name| format!("{op} args.{name}")));
        wanted.extend(ok.iter().map(|name| format!("{op} ok.{name}")));
    }
    let unheld: Vec<&String> = wanted.difference(&corpus).collect();
    assert!(
        unheld.is_empty(),
        "the corpus holds none of these the specification names: {unheld:?}"
    );
}

/// One record of each kind with every field set, nested ones too. A field added to any of
/// them stops this compiling until it is set here, and then fails the walk until the
/// specification names it.
fn full_records() -> Vec<Record> {
    let all = |text: &str| vec![text.to_string()];
    vec![
        Record::Blob(Blob {
            hash: weft_journal::blob_hash("x"),
            secret: true,
            text: "x".to_string(),
        }),
        Record::Run(Box::new(full_header())),
        Record::Intent(Intent {
            index: 0,
            op: "fs.write".to_string(),
            args: serde_json::json!({}),
        }),
        Record::Event(Event {
            index: 0,
            at_us: 1,
            op: "fs.write".to_string(),
            provenance: provenance("Fs.write", "out/report.txt"),
            args: serde_json::json!({}),
            result: serde_json::json!({ "ok": null }),
            previewed: true,
        }),
        Record::Resumed(Resumed {
            at_event: 1,
            at_ms: NOW_MS,
            wyrd: WYRD.to_string(),
            again: Some("writing `/work/out/report.txt`".to_string()),
        }),
        Record::End(End {
            events: 1,
            status: "ok".to_string(),
            value: Some(serde_json::json!("x")),
            error: Some("x".to_string()),
            output: weft_journal::blob_hash("[]"),
            performances: Some(1),
            duration_us: 1,
            ran: all("main"),
        }),
        Record::Key(KeyNote {
            id: sealer().key().id(),
        }),
        Record::Sealed(Sealed {
            hash: sealer().name("x"),
            secret: true,
            text: sealer().seal("x").1,
        }),
        Record::Tombstone(Tombstone {
            key: sealer().key().id(),
            at_ms: NOW_MS,
            by: "human:satchel".to_string(),
            authority: "retention policy 7".to_string(),
            payloads: 1,
            labels: all("private"),
            wyrd: WYRD.to_string(),
        }),
    ]
}

/// A header with every field set, nested ones too.
fn full_header() -> Header {
    let all = |text: &str| vec![text.to_string()];
    Header {
        wyrd: WYRD.to_string(),
        recorded_at_ms: NOW_MS,
        program: Program {
            path: "triage.wy".to_string(),
            source: weft_journal::blob_hash("x"),
            definitions: vec![Definition {
                kind: "fn".to_string(),
                name: "main".to_string(),
                hash: weft_journal::blob_hash("fn main"),
            }],
        },
        entry: "main".to_string(),
        grants: all("fs.read=data"),
        env: vec![EnvVar {
            name: "TOKEN".to_string(),
            value: Some(weft_journal::blob_hash("x")),
        }],
        seed: 1,
        max_steps: 1,
        clock: Clock {
            real: true,
            start_ms: 1,
        },
        cwd: "/work".to_string(),
        principal: Some(PrincipalRecord::of(
            &Principal::parse("human:satchel").unwrap(),
        )),
        credentials: vec![CredentialNote {
            authority: "api.github.com".to_string(),
            header: "authorization".to_string(),
            env: "GITHUB_AUTH".to_string(),
        }],
        redacted: Some(Redaction {
            from_head: weft_journal::blob_hash("head"),
            dropped_response_headers: all("x-account-id"),
        }),
        process: Some(ProcessNote {
            sdk: "weft-python 0.1.0".to_string(),
            ceiling: vec![Ceiling {
                guarantee: "journal".to_string(),
                granularity: "per call".to_string(),
            }],
            net_requests: Some(1),
        }),
        preview: true,
        durable: true,
        ledger: true,
        policies: recording().policies,
        labels: all("private=net:api.github.com"),
        clearances: all("private=fs:out"),
    }
}

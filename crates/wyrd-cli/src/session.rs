//! `wyrd session`: Weft for a process in any language (§15.4). It serves one
//! [`libweft::Session`] over JSON lines on standard input and output
//! ([`libweft::protocol`], `wyrd.session.v0`) — live, recorded to a journal, or replayed
//! from one, with a T0 ledger beside it if the operator asks — under the grants the
//! operator gives it, as `wyrd run` gives a program.

use std::io::{BufRead, BufWriter, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use libweft::protocol::{self, Ending, SCHEMA};
use libweft::{process_note, Session, SessionConfig};
use serde_json::{json, Value};
use weft_journal::{run_config, Clock, Recorder, Recording, Replay};
use wyrd_eval::{EvalError, Host, Run, RuntimeError};
use wyrd_syntax::Span;

use crate::{credentials, RunOptions, VERSION};

/// The flags of `wyrd session`.
#[derive(clap::Args, Debug)]
pub struct SessionArgs {
    /// Grant the session authority: `net=<host>`, `fs=<path>`, `fs.read=<path>`, or
    /// `fs.write=<path>`. Repeatable. Nothing is granted by default (§9.4).
    #[arg(long = "grant", value_name = "KIND=SCOPE")]
    pub grant: Vec<String>,
    /// Let the process read an environment variable through the session: `NAME` passes
    /// the real value through, `NAME=VALUE` sets one. Repeatable (§13.8).
    #[arg(long = "env", value_name = "NAME[=VALUE]")]
    pub env: Vec<String>,
    /// Attach a credential to requests to one service, from a variable the process
    /// never reads through the session: `HEADER@HOST[:PORT]=ENV` (ADR-0007).
    #[arg(long = "credential", value_name = "HEADER@HOST=ENV")]
    pub credential: Vec<String>,
    /// Act as this principal, a chain root first. Defaults to `human:operator` (§9.5).
    #[arg(long = "as", value_name = "PRINCIPAL")]
    pub act_as: Option<String>,
    /// The most requests the session's network may make. Past it, a request is denied.
    #[arg(long, value_name = "N")]
    pub net_requests: Option<u64>,
    /// How long one HTTP request may take, in seconds.
    #[arg(long, value_name = "SECONDS", default_value_t = 30)]
    pub net_timeout: u64,
    /// Record the session to a journal: every call, hash-chained, replayable.
    #[arg(long, value_name = "JOURNAL", conflicts_with = "replay")]
    pub record: Option<String>,
    /// Write a T0 ledger of the session to this file, beside a journal or alone: every
    /// call by what it touched and the hash of what passed, never the payload. It
    /// answers `wyrd why`, and does not replay (M28, M31.6).
    #[arg(long, value_name = "LEDGER", conflicts_with = "replay")]
    pub ledger: Option<String>,
    /// Replay a recorded session: every call is answered from the journal, under the
    /// grants, environment, and principal it was recorded with, and nothing reaches the
    /// world.
    #[arg(long, value_name = "JOURNAL")]
    pub replay: Option<String>,
    /// The process's main file, recorded by hash as the program's identity (and, on a
    /// replay, compared with the recorded one).
    #[arg(long, value_name = "FILE")]
    pub program: Option<String>,
    /// The SDK driving the session, with its version, as the journal will name it.
    #[arg(long, value_name = "NAME", default_value = "wyrd session")]
    pub sdk: String,
}

/// Serve a session on `input` and `output`; the exit code says whether it ended well.
///
/// # Errors
///
/// Returns an error reading or writing the session's streams or files.
pub fn session_command<R: BufRead, W: Write>(
    args: &SessionArgs,
    input: &mut R,
    output: &mut W,
) -> Result<i32> {
    if let Some(journal) = &args.replay {
        return replay_session(args, journal, input, output);
    }
    let options = match RunOptions::new("session")
        .with_flags(&args.grant, &args.env)
        .and_then(|options| options.acting_as(args.act_as.as_deref()))
    {
        Ok(options) => options,
        Err(why) => return refuse(output, &why),
    };
    let (attached, notes) = match credentials(&args.credential, &options.env) {
        Ok(found) => found,
        Err(why) => return refuse(output, &why),
    };
    let host = weft_host::RealHost::new()
        .context("finding the current directory")?
        .with_timeout(Duration::from_secs(args.net_timeout))
        .with_credentials(attached);
    let config = SessionConfig {
        grants: options.grants.clone(),
        env: options.env.clone(),
        principal: options.principal.clone(),
        net_requests: args.net_requests,
    };
    let recording = if args.record.is_some() || args.ledger.is_some() {
        Some(recording(args, &options, notes)?)
    } else {
        None
    };
    // The ledger is beneath the journal, as a run's is: it writes down what reached the
    // world.
    let Some(ledger_path) = &args.ledger else {
        return match serve_on(args, host, config, recording, input, output)? {
            Ok(served) => close(output, &served.ending, &served.summary(None), true),
            Err(code) => Ok(code),
        };
    };
    let file =
        std::fs::File::create(ledger_path).with_context(|| format!("creating {ledger_path}"))?;
    let header = recording.clone().context("the ledger's header")?;
    let mut ledger = Recorder::ledger(host, BufWriter::new(file), header)
        .with_context(|| format!("writing {ledger_path}"))?;
    let served = match serve_on(args, &mut ledger, config, recording, input, output)? {
        Ok(served) => served,
        Err(code) => return Ok(code),
    };
    let (_, written) = ledger
        .finish(&outcome_of(&served.ending, served.calls))
        .with_context(|| format!("finishing {ledger_path}"))?;
    let ledger = json!({
        "path": ledger_path,
        "records": written.records,
        "events": written.events,
        "head": written.head,
    });
    close(output, &served.ending, &served.summary(Some(ledger)), true)
}

/// What serving a session came to: how the process ended it, what it did, and the
/// journal it was recorded to, if it was.
struct Served {
    mode: &'static str,
    ending: Ending,
    calls: u64,
    stopped: Option<String>,
    journal: Option<Value>,
}

impl Served {
    /// The summary `close` is answered with: the journal and the ledger only when the
    /// session wrote them.
    fn summary(&self, ledger: Option<Value>) -> Value {
        let mut summary = json!({
            "schema": SCHEMA,
            "mode": self.mode,
            "calls": self.calls,
            "stopped": self.stopped,
        });
        if let Some(journal) = &self.journal {
            summary["journal"] = journal.clone();
        }
        if let Some(ledger) = ledger {
            summary["ledger"] = ledger;
        }
        summary
    }
}

/// Serve a session live on `host`, recording it to a journal if the operator asked:
/// what it came to, or the exit code of a session that could not start.
fn serve_on<H: Host, R: BufRead, W: Write>(
    args: &SessionArgs,
    host: H,
    config: SessionConfig,
    recording: Option<Recording>,
    input: &mut R,
    output: &mut W,
) -> Result<std::result::Result<Served, i32>> {
    let (Some(path), Some(recording)) = (&args.record, recording) else {
        let mut session = match Session::new(host, config) {
            Ok(session) => session,
            Err(why) => return refuse(output, &why).map(Err),
        };
        let ending = protocol::serve(&mut session, "live", &args.sdk, input, output)?;
        return Ok(Ok(Served {
            mode: "live",
            ending,
            calls: session.calls(),
            stopped: session.stopped().map(str::to_string),
            journal: None,
        }));
    };
    let file = std::fs::File::create(path).with_context(|| format!("creating {path}"))?;
    let recorder = Recorder::start(host, BufWriter::new(file), recording)
        .with_context(|| format!("writing {path}"))?;
    let mut session = match Session::new(recorder, config) {
        Ok(session) => session,
        Err(why) => return refuse(output, &why).map(Err),
    };
    let ending = protocol::serve(&mut session, "record", &args.sdk, input, output)?;
    let (calls, stopped) = (session.calls(), session.stopped().map(str::to_string));
    let outcome = outcome_of(&ending, calls);
    let (_, summary) = session
        .into_host()
        .finish(&outcome)
        .with_context(|| format!("finishing {path}"))?;
    Ok(Ok(Served {
        mode: "record",
        ending,
        calls,
        stopped,
        journal: Some(json!({
            "path": path,
            "records": summary.records,
            "events": summary.events,
            "head": summary.head,
        })),
    }))
}

/// The header of what a session records, journal or ledger: the process's main file,
/// its grants, environment, principal, and credentials by name, and its ceiling.
fn recording(
    args: &SessionArgs,
    options: &RunOptions,
    notes: Vec<weft_journal::CredentialNote>,
) -> Result<Recording> {
    let (program_path, source) = program(args)?;
    Ok(Recording {
        policies: Vec::new(),
        labels: Vec::new(),
        clearances: Vec::new(),
        durable: false,
        wyrd: VERSION.to_string(),
        recorded_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            }),
        program_path,
        source,
        definitions: Vec::new(),
        entry: "process".to_string(),
        grants: options.grants.written.clone(),
        env: options
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        seed: 0,
        max_steps: 0,
        clock: Clock {
            real: true,
            start_ms: 0,
        },
        cwd: std::env::current_dir()
            .map_or_else(|_| ".".to_string(), |dir| dir.display().to_string()),
        principal: options.principal.clone(),
        credentials: notes,
        process: Some(process_note(&args.sdk, args.net_requests)),
    })
}

/// Replay a recorded session: under the journal's grants, environment, principal, and
/// budget, with every call answered from the record.
fn replay_session<R: BufRead, W: Write>(
    args: &SessionArgs,
    path: &str,
    input: &mut R,
    output: &mut W,
) -> Result<i32> {
    if !args.grant.is_empty()
        || !args.env.is_empty()
        || !args.credential.is_empty()
        || args.act_as.is_some()
        || args.net_requests.is_some()
    {
        return refuse(
            output,
            "a replayed session runs under its journal's grants, environment, principal, and \
             budget; leave out --grant, --env, --credential, --as, and --net-requests",
        );
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let journal = match std::str::from_utf8(&bytes)
        .map_err(|e| format!("it is not UTF-8 text: {e}"))
        .and_then(|text| weft_journal::read(text).map_err(|broken| broken.to_string()))
    {
        Ok(journal) => journal,
        Err(why) => return refuse(output, &format!("`{path}` cannot be replayed: {why}")),
    };
    let Some(process) = journal.header.process.clone() else {
        return refuse(
            output,
            &format!("`{path}` is the journal of a Wyrd run: `wyrd replay {path}` replays it"),
        );
    };
    let recorded = match run_config(&journal) {
        Ok(config) => config,
        Err(why) => return refuse(output, &format!("the recorded configuration: {why}")),
    };
    let changed = match &args.program {
        Some(_) => {
            let (_, source) = program(args)?;
            Some(journal.source() != Some(source.as_str()))
        }
        None => None,
    };
    let config = SessionConfig {
        grants: recorded.grants,
        env: recorded.env,
        principal: recorded.principal,
        net_requests: process.net_requests,
    };
    let mut session = match Session::new(Replay::new(&journal), config) {
        Ok(session) => session,
        Err(why) => return refuse(output, &why),
    };
    let ending = protocol::serve(&mut session, "replay", &process.sdk, input, output)?;
    let calls = session.calls();
    let divergence = session.into_host().finish(&outcome_of(&ending, calls));
    let matched = divergence.is_none();
    let summary = json!({
        "schema": SCHEMA,
        "mode": "replay",
        "calls": calls,
        "journal": path,
        "matched": matched,
        "divergence": divergence.map(|d| json!({ "at": d.at, "recorded": d.recorded, "replayed": d.replayed })),
        "program_changed": changed,
    });
    close(output, &ending, &summary, matched)
}

/// The process's main file: its path, and its text to record by hash.
fn program(args: &SessionArgs) -> Result<(String, String)> {
    match &args.program {
        Some(path) => {
            let source =
                std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
            Ok((path.clone(), source))
        }
        None => Ok(("<process>".to_string(), String::new())),
    }
}

/// How the process said it ended, as a run's outcome: what the journal's end records,
/// and what a replay is compared with.
fn outcome_of(ending: &Ending, calls: u64) -> Result<Run, RuntimeError> {
    if ending.status == "ok" {
        Ok(Run {
            value: ending
                .value
                .as_deref()
                .map_or(wyrd_eval::Value::Unit, wyrd_eval::Value::str),
            output: Vec::new(),
            performances: calls,
            native: wyrd_eval::NativeStats::default(),
            actors: wyrd_eval::ActorStats::default(),
        })
    } else {
        let why = ending
            .error
            .clone()
            .unwrap_or_else(|| "the process ended in failure".to_string());
        Err(RuntimeError::new(
            EvalError::Other(why),
            Span { start: 0, end: 0 },
        ))
    }
}

/// Answer `close` with the session's summary. A process that never closed is gone,
/// and there is no one to answer.
fn close<W: Write>(output: &mut W, ending: &Ending, summary: &Value, well: bool) -> Result<i32> {
    if ending.id.is_null() && ending.error.is_some() {
        return Ok(1);
    }
    writeln!(output, "{}", json!({ "id": ending.id, "ok": summary }))?;
    output.flush()?;
    Ok(i32::from(!well))
}

/// A session that cannot start says so in place of its greeting.
fn refuse<W: Write>(output: &mut W, why: &str) -> Result<i32> {
    writeln!(output, "{}", json!({ "schema": SCHEMA, "refused": why }))?;
    output.flush()?;
    Ok(1)
}

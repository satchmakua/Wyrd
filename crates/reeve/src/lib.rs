//! Reeve: an agent that does work in a repository by running a Wyrd plan under a warrant
//! a person approves ([`docs/reeve.md`](../../docs/reeve.md), M18).
//!
//! The loop. A planner — itself a Wyrd program, holding only a narrowed and metered
//! `Model`, a `Fs` that may only write the plan's directory, and the toolchain — writes a
//! plan against the tool library from the request alone, revising it from the compiler's
//! diagnostics. Reeve assembles the plan with the library into a routine, checks it, and
//! derives its warrant: the capabilities the plan takes, scoped to the operator's
//! repository; its budgets; its effects; and the flags a person should see. A preview
//! makes the routine's observations and lists its acts without performing any. An
//! approval binds the routine's content hash and the warrant's: the same routine under
//! the same warrant then runs again without asking, and any change to either needs a new
//! approval. Execution does exactly what the preview listed, or stops before the first
//! act that differs.
//!
//! Reeve drives the `wyrd` toolchain in-process, through the same command line and the
//! same `--json` faces an operator uses.

pub mod routine;
pub mod warrant;
pub mod workspace;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};

use crate::routine::{assemble, Routine};
use crate::warrant::{derive, model_grants, render, Warrant};
use crate::workspace::{
    latest_journal, ledger_beside, next_journal, write, Approval, Config, ModelConfig, Workspace,
};

/// The planner: a Wyrd program that writes a plan for a request.
pub const PLANNER: &str = include_str!("../wyrd/planner.wy");

/// The one-page reference to Wyrd the planner's model is given: the card G1 measures.
pub const CARD: &str = include_str!("../../../bench/learnability-card.md");

/// `reeve` — do work in a repository under a warrant.
#[derive(Parser, Debug)]
#[command(name = "reeve", version, about, long_about = None)]
pub struct Cli {
    /// Emit machine-readable JSON instead of human-facing text.
    #[arg(long, global = true)]
    pub json: bool,
    /// The workspace: settings, plans, journals, and approvals.
    #[arg(long, global = true, default_value = ".reeve")]
    pub dir: PathBuf,
    /// The command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// What Reeve does.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Say, once, which repository Reeve works in and which models it may use.
    Init(Box<InitArgs>),
    /// Write a plan for a request: the planner's, or one written by hand (`--from`).
    Plan(PlanArgs),
    /// Show what a plan may do: its capabilities and their scopes, budgets, effects, and
    /// the flags to read before approving it.
    Warrant {
        /// The plan's name.
        name: String,
    },
    /// Run a plan with its observations made and its acts listed, none performed.
    Preview {
        /// The plan's name.
        name: String,
    },
    /// Approve a plan's routine under its warrant.
    Approve {
        /// The plan's name.
        name: String,
        /// Approve a warrant that flags private data, untrusted input, and an outbound
        /// channel together, or a scope its request does not name.
        #[arg(long)]
        accept_flows: bool,
    },
    /// Do exactly what the last preview listed, if its routine and warrant are approved.
    Execute {
        /// The plan's name.
        name: String,
    },
    /// Preview a plan, and if its routine and warrant are approved, execute it.
    Run {
        /// The plan's name.
        name: String,
    },
}

/// The operator's settings.
#[derive(Args, Debug)]
pub struct InitArgs {
    /// The repository, `owner/name`, every plan is held to.
    #[arg(long)]
    pub repo: String,
    /// `private` or `public`.
    #[arg(long, default_value = "private")]
    pub visibility: String,
    /// The GitHub API, or a server standing in for it.
    #[arg(long, default_value = "https://api.github.com")]
    pub api: String,
    /// The environment variable holding the `authorization` header: `Bearer <token>`.
    #[arg(long, default_value = "GITHUB_AUTH")]
    pub github_credential: String,
    /// Who the person is.
    #[arg(long, default_value = "human:operator")]
    pub principal: String,
    /// The model that writes plans, `provider/id`.
    #[arg(long, default_value = "anthropic/claude-opus-5-5")]
    pub planner: String,
    /// Where the planner's calls go, where that is not the provider's own endpoint.
    #[arg(long)]
    pub planner_endpoint: Option<String>,
    /// The environment variable that holds the planner's key.
    #[arg(long, default_value = "ANTHROPIC_API_KEY")]
    pub planner_credential: String,
    /// What the planner's model costs: `<in>:<out>`, dollars per million tokens.
    #[arg(long, default_value = "4:20")]
    pub planner_price: String,
    /// The most calls the planner may make for one plan.
    #[arg(long, default_value_t = 5)]
    pub planner_calls: u64,
    /// The most dollars the planner may spend on one plan.
    #[arg(long, default_value = "1.00")]
    pub planner_usd: String,
    /// The model a plan may hold to ask about text, if any.
    #[arg(long)]
    pub model: Option<String>,
    /// Where the plan's model calls go, where that is not the provider's own endpoint.
    #[arg(long)]
    pub model_endpoint: Option<String>,
    /// The environment variable that holds the plan's model key.
    #[arg(long, default_value = "ANTHROPIC_API_KEY")]
    pub model_credential: String,
    /// What the plan's model costs: `<in>:<out>`, dollars per million tokens.
    #[arg(long)]
    pub model_price: Option<String>,
    /// The most model calls a run may make.
    #[arg(long, default_value_t = 20)]
    pub model_calls: u64,
    /// The most model tokens a run may use.
    #[arg(long, default_value_t = 40_000)]
    pub model_tokens: u64,
    /// The most dollars a run may spend on model calls; needs `--model-price`.
    #[arg(long)]
    pub model_usd: Option<String>,
    /// The most acts any warrant allows one capability, whatever a plan proposes.
    #[arg(long, default_value_t = 25)]
    pub max_writes: u64,
}

/// A plan to make.
#[derive(Args, Debug)]
pub struct PlanArgs {
    /// The plan's name: letters, digits, `-`, and `_`.
    pub name: String,
    /// What to do, in a sentence or two. Nothing the repository says reaches the planner.
    #[arg(long)]
    pub request: String,
    /// A plan written by hand, in place of the planner's.
    #[arg(long)]
    pub from: Option<PathBuf>,
    /// The limits proposed for a plan written by hand: `{"labels": [...], "writes": n}`.
    #[arg(long, requires = "from")]
    pub limits: Option<PathBuf>,
}

/// Run one command: its output, and the exit code. 0 is done; 2 a run refused or
/// stopped; 3 a routine not yet approved.
///
/// # Errors
///
/// When the workspace cannot be read or written.
pub fn run(cli: &Cli) -> Result<(String, i32)> {
    let ws = Workspace::at(&cli.dir)?;
    match &cli.command {
        Command::Init(args) => init(&ws, args, cli.json),
        Command::Plan(args) => plan(&ws, args, cli.json),
        Command::Warrant { name } => {
            let (warrant, _) = warrant_of(&ws, name)?;
            let out = if cli.json {
                serde_json::to_string(&warrant)?
            } else {
                render(&warrant)
            };
            Ok((out, 0))
        }
        Command::Preview { name } => preview(&ws, name, cli.json),
        Command::Approve { name, accept_flows } => approve(&ws, name, *accept_flows, cli.json),
        Command::Execute { name } => execute(&ws, name, cli.json),
        Command::Run { name } => run_routine(&ws, name, cli.json),
    }
}

/// Run `wyrd` in-process with these arguments: its output and exit code.
///
/// # Errors
///
/// When the arguments are not ones `wyrd` takes, or a file it names cannot be read.
pub fn wyrd(args: &[String]) -> Result<(String, i32)> {
    let mut line = vec!["wyrd".to_string()];
    line.extend(args.iter().cloned());
    let cli = wyrd_cli::Cli::try_parse_from(line).context("the arguments Reeve gave `wyrd`")?;
    wyrd_cli::run(&cli)
}

fn path(p: &Path) -> String {
    p.display().to_string()
}

fn init(ws: &Workspace, args: &InitArgs, json: bool) -> Result<(String, i32)> {
    if args.repo.split('/').count() != 2 || args.repo.contains(char::is_whitespace) {
        bail!("`{}` is not a repository: write `owner/name`", args.repo);
    }
    if args.visibility != "private" && args.visibility != "public" {
        bail!("`--visibility` is `private` or `public`");
    }
    let config = Config {
        schema: "reeve.config.v0".into(),
        repo: args.repo.clone(),
        visibility: args.visibility.clone(),
        api: args.api.trim_end_matches('/').to_string(),
        github_credential: args.github_credential.clone(),
        principal: args.principal.clone(),
        planner: ModelConfig {
            id: args.planner.clone(),
            endpoint: args.planner_endpoint.clone(),
            credential: args.planner_credential.clone(),
            price: Some(args.planner_price.clone()),
            calls: args.planner_calls,
            tokens: None,
            usd: Some(args.planner_usd.clone()),
        },
        model: args.model.as_ref().map(|id| ModelConfig {
            id: id.clone(),
            endpoint: args.model_endpoint.clone(),
            credential: args.model_credential.clone(),
            price: args.model_price.clone(),
            calls: args.model_calls,
            tokens: Some(args.model_tokens),
            usd: args.model_usd.clone(),
        }),
        max_writes: args.max_writes,
    };
    ws.save_config(&config)?;
    let out = if json {
        json!({"schema": "reeve.init.v0", "dir": path(&ws.dir), "config": config}).to_string()
    } else {
        format!(
            "Reeve works in {} ({}), as {}; settings in {}",
            config.repo,
            config.visibility,
            config.agent(),
            path(&ws.dir.join("reeve.json"))
        )
    };
    Ok((out, 0))
}

/// The routine and warrant a plan has now, written beside it.
fn warrant_of(ws: &Workspace, name: &str) -> Result<(Warrant, Routine)> {
    let config = ws.config()?;
    let (request, source, limits) = ws.plan(name)?;
    let routine = match assemble(&source) {
        Ok(routine) => routine,
        Err(problems) => bail!("plan `{name}` does not check:\n  {}", problems.join("\n  ")),
    };
    let warrant = derive(name, &config, &request, &routine, &limits)?;
    let dir = ws.plan_dir(name)?;
    write(&dir.join("routine.wy"), &routine.source)?;
    write(
        &dir.join("warrant.json"),
        &serde_json::to_string_pretty(&warrant)?,
    )?;
    Ok((warrant, routine))
}

fn plan(ws: &Workspace, args: &PlanArgs, json: bool) -> Result<(String, i32)> {
    let config = ws.config()?;
    let dir = ws.plan_dir(&args.name)?;
    write(&dir.join("request.txt"), args.request.trim())?;
    for stale in [
        "plan.wy",
        "plan.limits.json",
        "plan.planning.json",
        "plan.unfinished.wy",
    ] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    let (planning, author) = match &args.from {
        Some(from) => {
            let source =
                std::fs::read_to_string(from).with_context(|| format!("reading {}", path(from)))?;
            write(&dir.join("plan.wy"), &source)?;
            let limits = match &args.limits {
                Some(limits) => std::fs::read_to_string(limits)
                    .with_context(|| format!("reading {}", path(limits)))?,
                None => "{}".to_string(),
            };
            write(&dir.join("plan.limits.json"), &limits)?;
            (
                json!({"converged": true, "rounds": 0, "written_by": config.principal}),
                config.principal.clone(),
            )
        }
        None => planned(ws, &config, &dir, &args.request)?,
    };
    let converged = planning.get("converged") == Some(&json!(true));
    let admitted = if converged {
        warrant_of(ws, &args.name)?;
        admit(ws, &dir, &config, &author)?
    } else {
        Value::Null
    };
    let out = if json {
        json!({"schema": "reeve.plan.v0", "plan": args.name, "planning": planning, "author": author, "admitted": admitted})
            .to_string()
    } else if converged {
        let checked = match planning.get("rounds").and_then(Value::as_u64).unwrap_or(0) {
            0 => "checked".to_string(),
            1 => "checked in its first round".to_string(),
            rounds => format!("checked in round {rounds}"),
        };
        format!(
            "plan `{}`: written by {author}, {checked}; see what it may do with `reeve warrant {}`",
            args.name, args.name
        )
    } else {
        format!(
            "plan `{}`: no plan that checks within five rounds; the last attempt and what was wrong with it are in {}",
            args.name,
            path(&dir)
        )
    };
    Ok((out, if converged { 0 } else { 2 }))
}

/// Run the planner for a request: what it reported, and who wrote the plan.
fn planned(ws: &Workspace, config: &Config, dir: &Path, request: &str) -> Result<(Value, String)> {
    let planner = ws.dir.join("planner.wy");
    write(&planner, PLANNER)?;
    let (grants, credential) = model_grants(&config.planner);
    let mut args = vec![
        "run".to_string(),
        path(&planner),
        "--json".into(),
        "--as".into(),
        config.agent(),
    ];
    for grant in grants {
        args.extend(["--grant".into(), grant]);
    }
    args.extend(["--grant".into(), format!("fs.write={}", path(dir))]);
    args.extend(["--credential".into(), credential]);
    for (name, value) in [
        ("REEVE_REQUEST", request.trim().to_string()),
        ("REEVE_REPO", config.repo.clone()),
        ("REEVE_LIBRARY", routine::LIBRARY.to_string()),
        ("REEVE_CARD", CARD.to_string()),
        ("REEVE_OUT", path(&dir.join("plan"))),
    ] {
        args.extend(["--env".into(), format!("{name}={value}")]);
    }
    let journal = next_journal(dir, "planner");
    args.extend(["--record".into(), path(&journal)]);
    args.extend(["--ledger".into(), path(&ledger_beside(&journal))]);
    let (out, _) = wyrd(&args)?;
    let report: Value =
        serde_json::from_str(&out).with_context(|| format!("the planner's report: {out}"))?;
    let planning = std::fs::read_to_string(dir.join("plan.planning.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({"converged": false, "rounds": 0, "problems": [report.get("error").cloned().unwrap_or(Value::Null)]}));
    let model = config
        .planner
        .id
        .split('/')
        .nth(1)
        .unwrap_or(&config.planner.id);
    let mut planning = planning;
    if let Value::Object(fields) = &mut planning {
        fields.insert(
            "models".into(),
            report.get("models").cloned().unwrap_or(Value::Null),
        );
        fields.insert("journal".into(), json!(path(&journal)));
        // What the journal and the ledger cost the planner's run, measured on it.
        let recorded = report.get("journal");
        for measure in ["run_us", "journal_us"] {
            let value = recorded.and_then(|r| r.get(measure)).cloned();
            fields.insert(measure.into(), value.unwrap_or(Value::Null));
        }
        fields.insert(
            "ledger".into(),
            report
                .pointer("/ledger/path")
                .cloned()
                .unwrap_or(Value::Null),
        );
        fields.insert(
            "ledger_us".into(),
            report
                .pointer("/ledger/ledger_us")
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    // Kept beside the plan, with what the planner itself wrote there.
    write(
        &dir.join("plan.planning.json"),
        &serde_json::to_string_pretty(&planning)?,
    )?;
    // A model's id names no separate version, so the version is the day it wrote the
    // plan: the model as it was served then.
    Ok((
        planning,
        format!("{}/model:{model}@{}", config.agent(), today()),
    ))
}

/// Admit the routine to the workspace's store: the library and the entry point as the
/// person's, the plan's definitions as their author's, against the request.
fn admit(ws: &Workspace, dir: &Path, config: &Config, author: &str) -> Result<Value> {
    let store = path(&ws.dir.join(".wyrd"));
    let plan = std::fs::read_to_string(dir.join("plan.wy")).context("reading the plan")?;
    let frame = match routine::frame(&plan) {
        Ok(frame) => frame,
        Err(problems) => bail!("the plan has no frame: {}", problems.join("; ")),
    };
    // The frame is the person's; the plan, admitted over it, its author's, against the
    // request it was written for. What is admitted is the routine that runs.
    let module = dir.join("admitted.wy");
    write(&module, &frame)?;
    let (first, code) = wyrd(&[
        "admit".into(),
        path(&module),
        "--author".into(),
        config.principal.clone(),
        "--store".into(),
        store.clone(),
        "--json".into(),
    ])?;
    if code != 0 {
        return Ok(json!({"admitted": false, "report": first}));
    }
    let (second, code) = wyrd(&[
        "admit".into(),
        path(&module),
        "--patch".into(),
        path(&dir.join("plan.wy")),
        "--author".into(),
        author.into(),
        "--instruction".into(),
        path(&dir.join("request.txt")),
        "--store".into(),
        store,
        "--json".into(),
    ])?;
    let report = serde_json::from_str::<Value>(&second).unwrap_or(Value::Null);
    Ok(json!({"admitted": code == 0, "report": report}))
}

/// The arguments that run the routine under its warrant.
fn run_args(ws: &Workspace, config: &Config, warrant: &Warrant, name: &str) -> Result<Vec<String>> {
    let dir = ws.plan_dir(name)?;
    let mut args = vec![
        "run".to_string(),
        path(&dir.join("routine.wy")),
        "--json".into(),
        "--as".into(),
        config.agent(),
        "--env".into(),
        format!("REEVE_API={}", config.api),
    ];
    for grant in &warrant.grants {
        args.extend(["--grant".into(), grant.clone()]);
    }
    for credential in &warrant.credentials {
        args.extend(["--credential".into(), credential.clone()]);
    }
    Ok(args)
}

/// What a preview's report says: its acts, or what refused it.
fn preview_facts(report: &Value) -> Value {
    let acts: Vec<Value> = report
        .pointer("/preview/acts")
        .and_then(Value::as_array)
        .map(|acts| {
            acts.iter()
                .map(|act| json!({"act": act.get("act"), "target": act.get("target"), "text": act.get("text")}))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "status": report.get("status"),
        "acts": acts,
        "returned": report.get("value"),
        "refused": report.get("limit"),
        "error": report.get("error"),
        "models": report.get("models"),
        "journal": report.pointer("/preview/journal"),
        "run_us": report.pointer("/preview/run_us"),
        "journal_us": report.pointer("/preview/journal_us"),
        "ledger": report.pointer("/ledger/path"),
        "ledger_us": report.pointer("/ledger/ledger_us"),
    })
}

/// What the plan returned, when it returned an error: GitHub's refusal, say, or a list
/// longer than Reeve reads. A preview says so, or it would read as one that merely
/// changes nothing.
fn returned_error(facts: &Value) -> Option<String> {
    let returned = facts.get("returned")?;
    if returned.get("kind")? != "variant" || returned.get("name")? != "Err" {
        return None;
    }
    let why = returned.pointer("/payload/0")?;
    Some(match why.get("value").and_then(Value::as_str) {
        Some(text) => text.to_string(),
        None => why.to_string(),
    })
}

/// What writing the run down cost it, as a person reads it: `journal 0.4 ms, ledger
/// 0.1 ms of 2.10 s (0.019%, 0.005%)`.
fn journal_cost(facts: &Value) -> Option<String> {
    let run = facts.get("run_us").and_then(Value::as_u64)?;
    let journal = facts.get("journal_us").and_then(Value::as_u64)?;
    if run == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let share = |us: u64| (us as f64 / 1_000.0, us as f64 * 100.0 / run as f64);
    #[allow(clippy::cast_precision_loss)]
    let seconds = run as f64 / 1_000_000.0;
    let (journal_ms, journal_share) = share(journal);
    Some(
        match facts.get("ledger_us").and_then(Value::as_u64).map(share) {
            Some((ledger_ms, ledger_share)) => format!(
                "journal {journal_ms:.1} ms, ledger {ledger_ms:.1} ms of {seconds:.2} s \
                 ({journal_share:.3}%, {ledger_share:.3}%)"
            ),
            None => format!("journal {journal_ms:.1} ms of {seconds:.2} s ({journal_share:.3}%)"),
        },
    )
}

fn preview(ws: &Workspace, name: &str, json: bool) -> Result<(String, i32)> {
    let (facts, warrant) = previewed(ws, name)?;
    let ok = facts.get("status") == Some(&json!("previewed"));
    let out = if json {
        json!({"schema": "reeve.preview.v0", "plan": name, "routine": warrant.routine, "warrant": warrant.hash, "preview": facts})
            .to_string()
    } else {
        preview_text(name, &facts)
    };
    Ok((out, if ok { 0 } else { 2 }))
}

/// Preview the plan under its warrant: what the preview's report says.
fn previewed(ws: &Workspace, name: &str) -> Result<(Value, Warrant)> {
    let config = ws.config()?;
    let (warrant, _) = warrant_of(ws, name)?;
    let journal = next_journal(&ws.plan_dir(name)?, "preview");
    let mut args = run_args(ws, &config, &warrant, name)?;
    args.extend(["--preview".into(), path(&journal)]);
    args.extend(["--ledger".into(), path(&ledger_beside(&journal))]);
    let (out, _) = wyrd(&args)?;
    let report: Value =
        serde_json::from_str(&out).with_context(|| format!("the preview's report: {out}"))?;
    Ok((preview_facts(&report), warrant))
}

fn preview_text(name: &str, facts: &Value) -> String {
    let acts = facts
        .get("acts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = String::new();
    if facts.get("status") != Some(&json!("previewed")) {
        let _ = writeln!(
            out,
            "preview of `{name}` stopped: {}",
            facts
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the run did not finish")
        );
        if !acts.is_empty() {
            let _ = writeln!(
                out,
                "before it stopped, it would have made {} act(s); it cannot be executed",
                acts.len()
            );
        }
        return out.trim_end().to_string();
    }
    let failed = returned_error(facts).map(|why| format!("the plan returned an error: {why}"));
    if acts.is_empty() {
        let _ = write!(out, "preview of `{name}`: it would change nothing");
        if let Some(cost) = journal_cost(facts) {
            let _ = write!(out, " ({cost})");
        }
        if let Some(failed) = failed {
            let _ = write!(out, "\n{failed}");
        }
        return out;
    }
    let _ = writeln!(
        out,
        "preview of `{name}`: {} act(s), none performed",
        acts.len()
    );
    for (i, act) in acts.iter().enumerate() {
        let text = act.get("text").and_then(Value::as_str).unwrap_or("");
        let _ = writeln!(
            out,
            "  {}. {} {}\n       {}",
            i + 1,
            act.get("act").and_then(Value::as_str).unwrap_or(""),
            act.get("target").and_then(Value::as_str).unwrap_or(""),
            text.chars().take(200).collect::<String>()
        );
    }
    if let Some(cost) = journal_cost(facts) {
        let _ = writeln!(out, "  ({cost})");
    }
    if let Some(failed) = failed {
        let _ = writeln!(out, "after them, {failed}");
    }
    let _ = write!(
        out,
        "to do exactly this: `reeve approve {name}`, then `reeve execute {name}`"
    );
    out
}

fn approve(ws: &Workspace, name: &str, accept_flows: bool, json: bool) -> Result<(String, i32)> {
    let config = ws.config()?;
    let (warrant, _) = warrant_of(ws, name)?;
    if warrant.needs_acceptance && !accept_flows {
        let flags: Vec<String> = warrant
            .flags
            .iter()
            .map(|f| format!("{} ({})", f.kind, f.detail))
            .collect();
        bail!(
            "the warrant for `{name}` flags {}: approving it takes `--accept-flows`",
            flags.join(" + ")
        );
    }
    let approval = Approval {
        plan: name.to_string(),
        routine: warrant.routine.clone(),
        warrant: warrant.hash.clone(),
        by: config.principal.clone(),
        at_ms: now_ms(),
        flows_accepted: accept_flows,
    };
    ws.approve(approval.clone())?;
    let out = if json {
        json!({"schema": "reeve.approve.v0", "approval": approval}).to_string()
    } else {
        format!(
            "approved `{name}`: routine {} under warrant {}, by {}; it runs again without asking until either changes",
            &warrant.routine[..12],
            &warrant.hash[..12],
            config.principal
        )
    };
    Ok((out, 0))
}

/// Today's date in UTC, `YYYY-MM-DD`.
fn today() -> String {
    civil(i64::try_from(now_ms() / 86_400_000).unwrap_or(0))
}

/// The date `days` after 1970-01-01, in the civil calendar.
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Whether the preview on disk is of this routine under this warrant: the program its
/// header recorded, by the hashes of its definitions, and the grants it ran under.
fn preview_matches(preview: &Path, warrant: &Warrant) -> Result<()> {
    let bytes = std::fs::read(preview)
        .with_context(|| format!("no preview at {}: run `reeve preview` first", path(preview)))?;
    let text = String::from_utf8(bytes).context("the preview is not text")?;
    let journal = weft_journal::read(&text)
        .map_err(|broken| anyhow::anyhow!("the preview's chain does not hold: {broken:?}"))?;
    let mut hashes: Vec<String> = journal
        .header
        .program
        .definitions
        .iter()
        .map(|d| d.hash.clone())
        .collect();
    hashes.sort_unstable();
    let routine = blake3::hash(hashes.join("\n").as_bytes())
        .to_hex()
        .to_string();
    if routine != warrant.routine {
        bail!(
            "the preview is of another routine: preview `{}` again",
            warrant.plan
        );
    }
    let mut recorded = journal.header.grants.clone();
    let mut granted = warrant.grants.clone();
    recorded.sort();
    granted.sort();
    if recorded != granted {
        bail!(
            "the preview ran under other grants than the warrant's: preview `{}` again",
            warrant.plan
        );
    }
    Ok(())
}

fn execute(ws: &Workspace, name: &str, json: bool) -> Result<(String, i32)> {
    let (warrant, _) = warrant_of(ws, name)?;
    if ws.approval(&warrant.routine, &warrant.hash)?.is_none() {
        let out = not_approved(name, &warrant, json);
        return Ok((out, 3));
    }
    let dir = ws.plan_dir(name)?;
    let Some(preview) = latest_journal(&dir, "preview") else {
        bail!("`{name}` has no preview to execute: `reeve preview {name}` first");
    };
    preview_matches(&preview, &warrant)?;
    let done = next_journal(&dir, "execution");
    let (out, _) = wyrd(&[
        "run".into(),
        path(&dir.join("routine.wy")),
        "--execute".into(),
        path(&preview),
        "--record".into(),
        path(&done),
        "--ledger".into(),
        path(&ledger_beside(&done)),
        "--json".into(),
    ])?;
    let report: Value =
        serde_json::from_str(&out).with_context(|| format!("the execution's report: {out}"))?;
    let execution = report.get("execution").cloned().unwrap_or(Value::Null);
    let complete = execution.get("complete") == Some(&json!(true));
    // What the journal and the ledger cost the execution, measured on it.
    let recorded = report.get("journal");
    let cost = json!({
        "run_us": recorded.and_then(|r| r.get("run_us")),
        "journal_us": recorded.and_then(|r| r.get("journal_us")),
        "ledger_us": report.pointer("/ledger/ledger_us"),
    });
    let out = if json {
        json!({"schema": "reeve.execute.v0", "plan": name, "status": report.get("status"), "execution": execution, "journal": path(&done), "ledger": report.pointer("/ledger/path"), "run_us": cost["run_us"], "journal_us": cost["journal_us"], "ledger_us": cost["ledger_us"]})
            .to_string()
    } else if complete {
        let measured = journal_cost(&cost).map_or_else(String::new, |c| format!(" ({c})"));
        format!(
            "executed `{name}`: {} of {} previewed act(s) performed; recorded {}{measured}",
            execution
                .get("performed")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            execution
                .get("previewed")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            path(&done)
        )
    } else {
        format!(
            "execution of `{name}` stopped after {} of {} previewed act(s): {}",
            execution
                .get("performed")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            execution
                .get("previewed")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            report
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("it parted from its preview")
        )
    };
    Ok((out, if complete { 0 } else { 2 }))
}

fn not_approved(name: &str, warrant: &Warrant, json: bool) -> String {
    if json {
        json!({"schema": "reeve.execute.v0", "plan": name, "status": "not-approved", "routine": warrant.routine, "warrant": warrant.hash})
            .to_string()
    } else {
        format!(
            "`{name}` is not approved under this warrant (routine {} · warrant {}): read `reeve warrant {name}`, then `reeve approve {name}`",
            &warrant.routine[..12],
            &warrant.hash[..12]
        )
    }
}

fn run_routine(ws: &Workspace, name: &str, json: bool) -> Result<(String, i32)> {
    let (facts, warrant) = previewed(ws, name)?;
    if facts.get("status") != Some(&json!("previewed")) {
        let out = if json {
            json!({"schema": "reeve.run.v0", "plan": name, "status": "refused", "preview": facts})
                .to_string()
        } else {
            preview_text(name, &facts)
        };
        return Ok((out, 2));
    }
    if ws.approval(&warrant.routine, &warrant.hash)?.is_none() {
        let out = if json {
            json!({"schema": "reeve.run.v0", "plan": name, "status": "not-approved", "preview": facts}).to_string()
        } else {
            format!(
                "{}\n{}",
                preview_text(name, &facts),
                not_approved(name, &warrant, false)
            )
        };
        return Ok((out, 3));
    }
    let (executed, code) = execute(ws, name, json)?;
    let out = if json {
        let executed: Value = serde_json::from_str(&executed).unwrap_or(Value::Null);
        json!({"schema": "reeve.run.v0", "plan": name, "status": if code == 0 { "executed" } else { "stopped" }, "preview": facts, "execution": executed})
            .to_string()
    } else {
        format!("{}\n{executed}", preview_text(name, &facts))
    };
    Ok((out, code))
}

#[cfg(test)]
mod tests {
    use super::civil;

    #[test]
    fn a_day_count_is_its_date() {
        assert_eq!(civil(0), "1970-01-01");
        assert_eq!(civil(11_016), "2000-02-29");
        assert_eq!(civil(20_776), "2026-11-19");
    }
}

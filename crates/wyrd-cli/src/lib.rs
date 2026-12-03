//! The `wyrd` toolchain — the agent-first CLI over the compiler front-end.
//!
//! > The toolchain is an API for agents first and a CLI for humans second, and is
//! > tested that way. (foundational design §16.5)
//!
//! Every subcommand therefore has a `--json` face with a stable, versioned schema
//! alongside its human rendering. Phase 0 exposes the commands the front-end,
//! checker, interpreter, and learnability harness can honestly back:
//!
//! - `wyrd tokens  <file>` — lex a `.wy` file to a token stream + diagnostics.
//! - `wyrd parse   <file>` — parse a `.wy` file to a module AST + diagnostics.
//! - `wyrd fmt     <file>` — render the one canonical form (§6.1).
//! - `wyrd elaborate <file>` — the program as it runs: grant contexts written out (§9.4).
//! - `wyrd defs    <file>` — list per-definition content hashes (§6.2).
//! - `wyrd holes   <file>` — open holes and the obligations a fill must meet (§6.6).
//! - `wyrd effects <file>` — the inferred/declared effect row per function (§9.3).
//! - `wyrd check   <file>` — every diagnostic, each with its repair (§6.3).
//! - `wyrd verify  <file>` — the obligation report: each class at its grade, and every
//!   check left to the run (§11.1).
//! - `wyrd test    <file>` — property tests of each contract: inputs its `requires`
//!   admits, its `ensures` checked, a failure shrunk to a smallest counterexample.
//! - `wyrd run     <file>` — run it, with the authority `--grant` gives it and no
//!   more (§9.4), as the principal `--as` names (§9.5); effects go to installed
//!   handlers (§9.3). `--record` journals it. A run that called a model says what its
//!   calls came to. `--preview` makes its observations and none of its acts, and says
//!   what it would do; `--execute` then does exactly that, or stops.
//! - `wyrd replay  <journal>` — run a recorded run again, offline, from its record (§13).
//! - `wyrd journal verify|show <journal>` — check a journal's chain; show what the run did.
//! - `wyrd admit   <file>` — admit a patch on the record: checked, with its author,
//!   instruction, and verification status kept in the store (§6.5).
//! - `wyrd authors <file>` — who wrote each definition an entry point reaches (§6.5).
//! - `wyrd bench`          — `WyrdBench`: repair coverage and convergence (§7.1).
//! - `wyrd hash    <file>` — the content address of a source file.
//! - `wyrd version`        — toolchain identity and current phase.
//!
//! The command *logic* lives here as functions returning strings, so it is unit- and
//! integration-testable without spawning a process; `main.rs` is a thin wrapper that
//! does the file IO and printing.

mod audit;
mod component;
mod durable;
mod evidence;
mod flows;
mod journal;
mod keys;
mod ledger;
mod lsp;
mod policy;
mod preview;
mod property;
mod reach;
mod session;
mod spend;
mod store;
mod verify;
mod why;

pub use journal::{redact_report, replay_report, show_report, verify_report};
pub use keys::{shred_report, Keys, KEYS};
pub use ledger::{LedgerAt, LEDGERS};
pub use preview::{execute_report, execution_credentials, Keeping};
pub use property::test_report;
pub use session::{session_command, SessionArgs};
pub use spend::ModelUse;
pub use store::{admit_report, authors_report, Admit, Admitted};
pub use verify::obligations_report;
pub use why::{why_report, Asked};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use wyrd_check::check_module;
use wyrd_eval::{Grants, Host, Ungranted};
use wyrd_store::{ContentHash, Store};
use wyrd_syntax::ast::{Expr, FnBody, Item, Lit, Module, Type};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::{
    erase_locals, format_item, format_module, format_source, lex, parse, Span, TokenKind,
};

/// The current build's version, from Cargo.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A one-line description of where the project is on the roadmap.
pub const PHASE: &str =
    "Phase 0 — Kernel and Phase 1 — Authority: gates met, on the interpreter (M0–M14.5); Reeve's milestones shipped (M15–M18.5); Phase 2 — Execution: gate met — native code and tiered runs (M19–M20.6), the kernel built on one machine (M21), durable runs (M22), the WebAssembly component target (M23), ridden once on a durable component host as an experiment, actors and supervision (M24); Phase 3 — Assurance: gate met — the obligation report (M25), exhaustiveness and a typed `let` (M26), property tests for contracts (M27), the T0 ledger on every run (M28), policy (M29), `wyrd audit` (M30); Phase 4 — Flow: labels on values, held at the sinks (M31), declassification (M32), labels at declared boundaries, as advice (M33), flows in policy (M34), labeled payloads sealed under a key kept apart from the record, and erased by destroying it (M35); Weft in the toolkit: the Python SDK as a wheel that carries `wyrd` (M31.5), evidence cited by hash (M31.6), WyrdBench through gatecheck on four models (M31.7), the journal format written down, with a conformance corpus and a second verifier (M31.8); next: signed journals (M36)";

/// `wyrd` — the language and runtime toolchain for machine-authored code.
#[derive(Parser, Debug)]
#[command(name = "wyrd", version = VERSION, about, long_about = None)]
pub struct Cli {
    /// Emit machine-readable JSON instead of human-facing text.
    #[arg(long, global = true)]
    pub json: bool,

    /// The command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// The subcommands the walking skeleton supports.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Tokenize a `.wy` source file.
    Tokens {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Parse a `.wy` source file into a module AST.
    Parse {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Render a `.wy` file in canonical form (§6.1), its comments kept (ADR-0030).
    Fmt {
        /// Path to a `.wy` file.
        file: String,
        /// Write the canonical form back to the file, rather than print it. A file that
        /// does not parse is left as it is.
        #[arg(long)]
        write: bool,
    },
    /// Print a program as it runs: each grant context written out as the explicit
    /// arguments it stands for (§9.4).
    Elaborate {
        /// Path to a `.wy` file.
        file: String,
    },
    /// List each definition's content hash (§6.2).
    Defs {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Enumerate declared-but-unimplemented definitions and their obligations (§6.6).
    Holes {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Show each function's effect row, inferred or declared (§9.3).
    Effects {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Check a `.wy` file — syntax, names, effects, capabilities, and body rules —
    /// and report every diagnostic with its machine-applicable repair (§6.3).
    Check {
        /// Path to a `.wy` file.
        file: String,
        /// Hold the module to the policies in FILE (M29): each function whose row holds
        /// an effect one denies outright is a diagnostic. Repeatable.
        #[arg(long = "policy", value_name = "FILE")]
        policy: Vec<String>,
    },
    /// Read policy files (§11.4, M29): each policy in canonical form, with its hash and
    /// where each of its rules is held. A file that does not check is reported.
    Policy {
        /// Paths to `.wyp` files.
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// Report a `.wy` file's obligations (§11.1): for each definition, each structural
    /// class at the grade it is held, every check left to the run, and each contract
    /// with the tier that could discharge it. Nothing is reported as proved.
    Verify {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Property-test a `.wy` file's contracts (§11.1's deep tier): each function that
    /// states a `requires` or an `ensures` is run on generated inputs its `requires`
    /// admits, each `ensures` is checked on what it gave back, and a failure is shrunk to
    /// a smallest counterexample. Exits 1 when a contract fails.
    Test {
        /// Path to a `.wy` file.
        file: String,
        /// How many inputs each contract is tested at.
        #[arg(long, default_value_t = wyrd_eval::property::DEFAULT_CASES)]
        cases: u32,
        /// The seed inputs are drawn from: the same seed draws the same inputs.
        #[arg(long, default_value_t = 0)]
        seed: u64,
    },
    /// Compile a `.wy` file's integer core to native code with Cranelift (§16.2), and
    /// say which functions compiled and, for each that did not, why.
    Build {
        /// Path to a `.wy` file.
        file: String,
    },
    /// Run a `.wy` program (§9.3 — effects are answered by installed handlers).
    Run(RunArgs),
    /// Audit an entry point before anything runs (§16.1, M30): the most it can perform
    /// and the authority it takes, every definition it reaches and who wrote it, what
    /// the checker held it to, and whether a run would start under the grants and
    /// policies given. Runs nothing. Exits 1 when the module does not check, or when
    /// the run given would be refused before it starts.
    Audit(AuditArgs),
    /// Serve Weft to a process in any language, over JSON lines on standard input and
    /// output (`wyrd.session.v0`): its calls brokered under the grants given, and
    /// journaled or replayed at call granularity (§15.4).
    Session(SessionArgs),
    /// Serve an editor over the Language Server Protocol, on standard input and output:
    /// `wyrd check`'s diagnostics as the code is written, each repair as a quick fix,
    /// formatting in canonical form, and an outline of the module's definitions.
    Lsp,
    /// Run a recorded run again, offline, answering every interaction from its
    /// journal, and say where it parts from the record if it does (§13.1).
    Replay {
        /// Path to a journal written by `wyrd run --record`.
        journal: String,
        /// Replay this program in place of the recorded one, against the recorded
        /// interactions.
        #[arg(long, value_name = "FILE")]
        program: Option<String>,
        /// Replay with the module's integer core compiled to native code (M20): a run
        /// recorded either way replays either way.
        #[arg(long)]
        compiled: bool,
        /// Where the journal's key is kept (M35), in place of `.wyrd/keys`: a journal
        /// that seals payloads replays only with its key, and without it stops at the
        /// first interaction that holds one, saying so.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
    /// Why an output of a recorded run is what it is: the interaction, the code that
    /// ran before it and who wrote it, the authority, every observation before it, and
    /// what the run was pinned to — run-level, an upper bound, and saying so (§13.1).
    #[command(group(clap::ArgGroup::new("asked").required(true).args(["output", "event", "result"])))]
    Why {
        /// Path to a journal or a ledger. Left out, the ledgers in `.wyrd/ledger/` are
        /// asked (M28): for `--output`, the newest run whose write left the file as it is
        /// now; for `--event` or `--result`, the newest run.
        journal: Option<String>,
        /// A file the run wrote, as the program named it or where it is.
        #[arg(long, value_name = "PATH")]
        output: Option<String>,
        /// One interaction, by its index (`wyrd journal show` numbers them).
        #[arg(long, value_name = "N")]
        event: Option<usize>,
        /// The run's result: its value and what it printed.
        #[arg(long)]
        result: bool,
        /// The store to read authors from.
        #[arg(long, value_name = "DIR", default_value = ".wyrd")]
        store: String,
        /// Where a run's key is kept (M35), in place of `.wyrd/keys`: with it, a result
        /// that was sealed is shown, and a file is held to the keyed hash of what a run
        /// wrote to it.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
    /// Read a journal: check its chain, show what the run did, copy it without named
    /// response headers, or destroy the key it is sealed under.
    Journal {
        /// What to do with the journal.
        #[command(subcommand)]
        action: JournalAction,
    },
    /// Durable runs (§13.5): go on with a run that `wyrd run --durable` journaled, from
    /// where it stopped.
    Durable {
        /// What to do with the durable run.
        #[command(subcommand)]
        action: DurableAction,
    },
    /// Admit a change to a module on the record (§6.5): apply the patch, check the
    /// result, and record who wrote each definition it changes, against what
    /// instruction, and what was checked. Without `--patch`, record the module's
    /// definitions as they stand.
    Admit {
        /// Path to the module.
        module: String,
        /// A file of definitions, each replacing the module's of the same name, or
        /// added if it has none.
        #[arg(long, value_name = "FILE")]
        patch: Option<String>,
        /// Who wrote it, as a principal chain, root first: `human:satchel`, or
        /// `human:satchel/agent:patchbot/model:claude-x@2026-05`.
        #[arg(long, value_name = "PRINCIPAL")]
        author: String,
        /// Hold the admission to the policies in FILE (M29): a `deny admit` rule that
        /// holds refuses it, and nothing is written. Repeatable.
        #[arg(long = "policy", value_name = "FILE")]
        policy: Vec<String>,
        /// The instruction or specification it was written against.
        #[arg(long, value_name = "FILE")]
        instruction: Option<String>,
        /// The store's directory.
        #[arg(long, value_name = "DIR", default_value = ".wyrd")]
        store: String,
    },
    /// Who wrote what: each definition an entry point reaches, with its author as the
    /// store records it (§6.5).
    Authors {
        /// Path to the module.
        module: String,
        /// The entry point to start from.
        #[arg(long, default_value = "main")]
        entry: String,
        /// Only definitions whose author's chain this names: `model:claude-x` (every
        /// version), `model:claude-x@2026-05`, `human:satchel`, `agent:patchbot`.
        #[arg(long, value_name = "PRINCIPAL")]
        by: Option<String>,
        /// The store's directory.
        #[arg(long, value_name = "DIR", default_value = ".wyrd")]
        store: String,
    },
    /// Run `WyrdBench` and report repair coverage and convergence (§7.1, G9).
    Bench,
    /// Print the content hash (BLAKE3) of a source file.
    Hash {
        /// Path to a file.
        file: String,
    },
    /// Print version and phase information.
    Version,
}

/// `wyrd audit`'s arguments: what to audit, and the run to judge it under.
#[derive(clap::Args, Debug)]
pub struct AuditArgs {
    /// Path to a `.wy` file.
    pub file: String,
    /// The entry point to audit.
    #[arg(long, default_value = "main")]
    pub entry: String,
    /// A grant a run would be given, as `wyrd run` takes it. Repeatable.
    #[arg(long = "grant", value_name = "KIND=SCOPE")]
    pub grant: Vec<String>,
    /// The principal a run would act as.
    #[arg(long = "as", value_name = "PRINCIPAL")]
    pub act_as: Option<String>,
    /// Hold the entry point to the policies in FILE (M29). Repeatable.
    #[arg(long = "policy", value_name = "FILE")]
    pub policy: Vec<String>,
    /// The store's directory, for who wrote each definition (`wyrd admit`).
    #[arg(long, value_name = "DIR", default_value = ".wyrd")]
    pub store: String,
    /// A label a run would put on what a source answers, as `wyrd run` takes it (M33).
    /// The checker cannot follow it, so the audit takes it to reach every sink.
    /// Repeatable.
    #[arg(long = "label", value_name = "LABEL=PLACE")]
    pub label: Vec<String>,
    /// A clearance a run would be given, as `wyrd run` takes it (M33): the audit says,
    /// for each label and each place the grants let a sink send to, whether it is
    /// cleared there. Repeatable.
    #[arg(long = "clear", value_name = "LABEL=PLACE")]
    pub clear: Vec<String>,
}

/// `wyrd audit`: the run it is judged under is the one the flags name, if they name one.
fn audit_command(args: &AuditArgs, json: bool) -> Result<(String, i32)> {
    let file = &args.file;
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let grants = Grants::parse(&args.grant).map_err(anyhow::Error::msg)?;
    let rules =
        wyrd_eval::labels::Rules::parse(&args.label, &args.clear).map_err(anyhow::Error::msg)?;
    let principal = match &args.act_as {
        Some(chain) => {
            wyrd_eval::Principal::parse(chain).map_err(|why| anyhow::anyhow!("--as: {why}"))?
        }
        None => wyrd_eval::operator(),
    };
    let held = match policy::load(&policy::read_files(&args.policy)?, "wyrd.audit.v0", json) {
        Ok(held) => held,
        Err(report) => return Ok((report, 1)),
    };
    let log = read_store(&args.store)?;
    let given = !args.grant.is_empty() || args.act_as.is_some();
    let (report, failed) = audit::audit_report(
        &audit::Audit {
            path: file,
            source: &source,
            entry: &args.entry,
            run: given.then_some((&grants, &principal)),
            policies: held.as_deref(),
            store: log.as_deref(),
            rules: (!rules.is_empty()).then_some(&rules),
        },
        json,
    );
    Ok((report, i32::from(failed)))
}

/// The flags of `wyrd run`. Each bool is a flag of its own on the command line, not a
/// state to be folded into another.
#[derive(clap::Args, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct RunArgs {
    /// Path to a `.wy` file. With `--execute`, the program to hold to the preview in
    /// place of the one the preview recorded; left out, that one is run.
    #[arg(required_unless_present = "execute")]
    pub file: Option<String>,
    /// The function to call. Defaults to `main`.
    #[arg(long, default_value = "main")]
    pub entry: String,
    /// Seed for the default `random` handler, so runs are reproducible (§13.2).
    #[arg(long, default_value_t = 0)]
    pub seed: u64,
    /// The run's budget of evaluation steps. A run that uses it all is stopped
    /// with a diagnostic rather than left to spin.
    #[arg(long, default_value_t = DEFAULT_MAX_STEPS)]
    pub max_steps: u64,
    /// Grant the run authority: `net=<host>`, `fs=<path>`, `fs.read=<path>`,
    /// `fs.write=<path>`, or `model=<provider>/<id>` — a model, by its exact id. Two
    /// more say what is known of a granted model: `model.price=<provider>/<id>=<in>:<out>`,
    /// in dollars per million input and output tokens, which a budget in dollars
    /// needs; and `model.endpoint=<provider>=<url>`, to send that provider's calls to
    /// a gateway. And some narrow what was granted, before the program holds it:
    /// `net.methods=GET,POST` (the kinds of request), `net.requests=<n>` (how many),
    /// `model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` (budgets), and
    /// `<Capability>.<parameter>=<value>` (what a capability the program declares may
    /// be given). Repeatable. Nothing is granted by default (§9.4).
    #[arg(long = "grant", value_name = "KIND=SCOPE")]
    pub grant: Vec<String>,
    /// Let the program see an environment variable: `NAME` passes the real value
    /// through, `NAME=VALUE` sets one. Repeatable. It sees no others (§13.8).
    #[arg(long = "env", value_name = "NAME[=VALUE]")]
    pub env: Vec<String>,
    /// Let `clock.now()` read the real clock, and `clock.sleep(ms)` really wait,
    /// rather than the run keeping its own virtual clock.
    #[arg(long)]
    pub real_clock: bool,
    /// Record the run to a journal: every external interaction, hash-chained,
    /// so it can be verified and replayed offline (§13).
    #[arg(long, value_name = "JOURNAL")]
    pub record: Option<String>,
    /// Run durably, journaled to JOURNAL (§13.5): recorded as `--record` records, with
    /// each record synced as it is written and each act written down before it is made,
    /// so that a run that stops — killed, or the machine gone — can be resumed where it
    /// stopped with `wyrd durable resume`. A run that reaches a `durable fn` needs it.
    #[arg(long, value_name = "JOURNAL", conflicts_with_all = ["record", "preview", "execute"])]
    pub durable: Option<String>,
    /// Preview the run to a journal: make every observation — reads, GETs, model
    /// calls — and none of its acts — writes, and requests other than GET — and say
    /// what it would do. Nothing is written or sent.
    #[arg(long, value_name = "JOURNAL", conflicts_with_all = ["record", "execute"])]
    pub preview: Option<String>,
    /// Execute a preview: run again under what the preview ran under, with every
    /// observation answered from it, and perform each act only if it is the act the
    /// preview recorded next. The run stops before the first that is not.
    #[arg(
        long,
        value_name = "PREVIEW",
        conflicts_with_all = ["grant", "env", "real_clock", "act_as", "credential", "entry", "seed", "max_steps"]
    )]
    pub execute: Option<String>,
    /// Run as this principal: a chain, root first — `human:satchel`, or
    /// `human:satchel/agent:patchbot` for an agent acting for a person. Defaults
    /// to `human:operator` (§9.5).
    #[arg(long = "as", value_name = "PRINCIPAL")]
    pub act_as: Option<String>,
    /// Attach a credential to requests to one service, from an environment variable
    /// the program never sees: `HEADER@HOST[:PORT]=ENV`, such as
    /// `x-api-key@api.example.com=EXAMPLE_KEY`. The host adds it to requests to that
    /// exact authority only, over HTTPS (or to this machine), and the journal records
    /// which credential was attached, never its value. Repeatable (§9.4).
    #[arg(long = "credential", value_name = "HEADER@HOST=ENV")]
    pub credential: Vec<String>,
    /// How long one HTTP request may take, in seconds, from connecting to the last
    /// byte of the response.
    #[arg(long, value_name = "SECONDS", default_value_t = 30)]
    pub net_timeout: u64,
    /// How long one model call may take, in seconds, from connecting to the last byte
    /// of the answer. A model writing a long answer takes minutes, not seconds.
    #[arg(long, value_name = "SECONDS", default_value_t = 600)]
    pub model_timeout: u64,
    /// Run the entry point as compiled code: the integer core, compiled with Cranelift
    /// (§16.2). The entry point and everything it calls have to be in the core — `Int`
    /// and `Bool`, no effects — or the run is refused with the reason. Compiled code
    /// reaches nothing outside itself, so it takes no grants.
    #[arg(
        long,
        conflicts_with_all = ["grant", "env", "real_clock", "record", "durable", "preview", "execute", "act_as", "credential", "component"]
    )]
    pub native: bool,
    /// Run with the module's integer core compiled (M20): each function in it runs as
    /// native code when it is called, and everything else — every effect, grant, and
    /// interaction with the world — runs on the interpreter as it always does, so the
    /// run and its journal are the same either way.
    #[arg(long, conflicts_with_all = ["native", "execute"])]
    pub compiled: bool,
    /// Make the run inside Weft's WebAssembly component, under Wasmtime (M23): the
    /// parser, checker, interpreter, broker, and journal built for wasm32, every
    /// interaction crossing out to this host, which carries it out as it would for a run
    /// made here. Name the module that `cargo build --release -p weft-component
    /// --target wasm32-unknown-unknown` writes, or a component made from it.
    #[arg(
        long,
        value_name = "WASM",
        conflicts_with_all = ["native", "compiled", "preview", "execute", "durable"]
    )]
    pub component: Option<String>,
    /// Write the run's ledger to LEDGER (§13.3, M28): what ran, as whom, under which
    /// grants, and each interaction with the world by what it touched and the hash of
    /// what passed, never a payload. Enough for `wyrd why`, not for replay. Unless told
    /// otherwise, every run writes one, to `.wyrd/ledger/run-<n>.wyl`; a run inside the
    /// component writes none yet.
    #[arg(
        long,
        value_name = "LEDGER",
        conflicts_with_all = ["no_ledger", "native", "component"]
    )]
    pub ledger: Option<String>,
    /// Write no ledger for this run.
    #[arg(long)]
    pub no_ledger: bool,
    /// Hold the run to the policies in FILE (§11.4, M29): refused before it starts if
    /// its grants, principal, or entry row break one, and stopped at an effect one
    /// denies the principal acting. Its journal and ledger name each policy by hash.
    /// Repeatable. An execution or a resumption is held to the policies it recorded.
    #[arg(
        long = "policy",
        value_name = "FILE",
        conflicts_with_all = ["native", "component", "execute"]
    )]
    pub policy: Vec<String>,
    /// Label what a source answers (§11.3, M31): `<label>=fs:<path>` for what is read
    /// at or beneath a path, `<label>=net:<host>` for what a host answers,
    /// `<label>=model:<provider>/<id>` for what a model answers, and
    /// `<label>=env:<NAME>` for a variable's value. A value keeps its labels through
    /// what the program computes, and an operation that would send it out of the run
    /// where they are not cleared is refused. One label to a flag; repeatable. An
    /// execution or a resumption is held to the labels it recorded.
    #[arg(
        long = "label",
        value_name = "LABEL=PLACE",
        conflicts_with_all = ["native", "compiled", "component", "execute"]
    )]
    pub label: Vec<String>,
    /// Let data carrying a label leave the run for a place (M31): `<label>=fs:<path>`
    /// for a write at or beneath a path, `<label>=net:<host>` for a request to a host,
    /// and `<label>=model:<provider>/<id>` for a call to a model. Nothing is cleared by
    /// default. One label to a flag; repeatable.
    #[arg(
        long = "clear",
        value_name = "LABEL=PLACE",
        conflicts_with_all = ["native", "compiled", "component", "execute"]
    )]
    pub clear: Vec<String>,
    /// Keep the run's key in DIR (§13.4, M35), in place of `.wyrd/keys`. A run that
    /// records a payload carrying a label seals it in its journal, and names it in its
    /// ledger by a keyed hash, under a key made for that run and kept in a file of its
    /// own, never in the journal or the ledger. Whoever holds the file reads what was
    /// sealed. With `--execute`, also where the preview's key is looked for.
    #[arg(long, value_name = "DIR", conflicts_with_all = ["native", "component"])]
    pub keys: Option<String>,
}

/// `wyrd run`: the operator's flags become the run's options, and the one place the
/// toolchain takes hold of the real world hands it to the run — which reaches it only
/// as far as the grants allow.
fn run_command(args: &RunArgs, json: bool) -> Result<(String, i32)> {
    if let Some(preview) = &args.execute {
        return execute_command(args, preview, json);
    }
    if args.native {
        return native_command(args, json);
    }
    let Some(file) = &args.file else {
        anyhow::bail!("name the program to run");
    };
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let mut options = RunOptions::new(&args.entry)
        .with_flags(&args.grant, &args.env)
        .and_then(|options| options.acting_as(args.act_as.as_deref()))
        .map_err(anyhow::Error::msg)?;
    options.seed = args.seed;
    options.max_steps = args.max_steps;
    options.real_clock = args.real_clock;
    options.record = args
        .record
        .as_ref()
        .or(args.durable.as_ref())
        .map(std::path::PathBuf::from);
    options.durable = args.durable.is_some();
    options.preview = args.preview.as_ref().map(std::path::PathBuf::from);
    options.ledger = ledger_at(args);
    options.keys = Some(Keys::at(args.keys.as_deref()));
    let files = policy::read_files(&args.policy)?;
    options.policies = match policy::load(&files, "wyrd.run.v0", json) {
        Ok(held) => held,
        Err(report) => return Ok((report, 1)),
    };
    if !args.label.is_empty() || !args.clear.is_empty() {
        let rules = wyrd_eval::labels::Rules::parse(&args.label, &args.clear)
            .map_err(anyhow::Error::msg)?;
        options.labels = Some(std::sync::Arc::new(rules));
    }
    if args.compiled {
        let labeled = carries_labels(&parse(&source).module, &options.grants);
        if let Some(why) = labeled {
            return Ok((
                labels_not_compiled(file, &options, "--compiled", why, json),
                1,
            ));
        }
        let native = wyrd_native::compile(&parse(&source).module).map_err(anyhow::Error::msg)?;
        let report = native.report();
        options.compiled = Some((report.iter().filter(|f| f.native).count(), report.len()));
    }
    let (credentials, notes) =
        credentials(&args.credential, &options.env).map_err(anyhow::Error::msg)?;
    options.credentials = notes;
    let mut host = weft_host::RealHost::new()
        .context("finding the current directory")?
        .with_timeout(std::time::Duration::from_secs(args.net_timeout))
        .with_model_timeout(std::time::Duration::from_secs(args.model_timeout))
        .with_credentials(credentials);
    if let Some(component) = &args.component {
        // A run inside the component is given no label and no clearance, and so no
        // `Declassify` either (M32): its report could not say what it declassified.
        if !options.grants.declassify.is_empty() {
            anyhow::bail!(
                "`--grant declassify=…` cannot be given with `--component`: a run inside the \
                 component is given no labels, no clearances, and no `Declassify` yet"
            );
        }
        let (report, failed) =
            component::run_report(file, &source, &options, component, host, json);
        return Ok((report, i32::from(failed)));
    }
    let (report, failed) = run_report(file, &source, &options, &mut host, json);
    Ok((report, i32::from(failed)))
}

/// Where a run's ledger goes (M28): where `--ledger` says, nowhere with `--no-ledger`,
/// and otherwise the next `run-<n>.wyl` in `.wyrd/ledger/`.
fn ledger_at(args: &RunArgs) -> Option<LedgerAt> {
    if args.no_ledger {
        return None;
    }
    Some(match &args.ledger {
        Some(path) => LedgerAt::File(path.into()),
        None => LedgerAt::Next(LEDGERS.into()),
    })
}

/// `wyrd run --execute <preview>`: the preview says what the run runs under, so the
/// operator's part is the real world it acts on — and the credentials the preview
/// named, read again from the environment, since no journal ever held them.
fn execute_command(args: &RunArgs, preview: &str, json: bool) -> Result<(String, i32)> {
    let bytes = std::fs::read(preview).with_context(|| format!("reading {preview}"))?;
    let program = match &args.file {
        Some(file) => Some((
            file.as_str(),
            std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?,
        )),
        None => None,
    };
    // A journal that cannot be read gets no credentials; the report says why.
    let credentials = match execution_credentials(&bytes) {
        Ok((credentials, _)) => credentials,
        Err(why) if why.starts_with("--credential") => anyhow::bail!(
            "{}: the preview attached it, so executing it needs it too",
            why.trim_start_matches("--credential: ")
        ),
        Err(_) => Vec::new(),
    };
    let mut host = weft_host::RealHost::new()
        .context("finding the current directory")?
        .with_timeout(std::time::Duration::from_secs(args.net_timeout))
        .with_model_timeout(std::time::Duration::from_secs(args.model_timeout))
        .with_credentials(credentials);
    let record = args.record.as_ref().map(std::path::PathBuf::from);
    let keeping = Keeping {
        record: record.as_deref(),
        ledger: ledger_at(args),
        keys: Keys::at(args.keys.as_deref()),
    };
    let (report, failed) = execute_report(
        preview,
        &bytes,
        program
            .as_ref()
            .map(|(path, source)| (*path, source.as_str())),
        &mut host,
        &keeping,
        json,
    );
    Ok((report, i32::from(failed)))
}

/// Read `--credential HEADER@HOST[:PORT]=ENV` flags: each value comes from the
/// environment here, at the edge, and goes only to the host. A credential's variable
/// cannot also be given to the program with `--env`.
///
/// # Errors
///
/// Returns a message naming the first flag that is malformed, names a variable that is
/// not set, or names one the program would see.
pub fn credentials(
    specs: &[String],
    env: &BTreeMap<String, Option<String>>,
) -> Result<
    (
        Vec<weft_host::Credential>,
        Vec<weft_journal::CredentialNote>,
    ),
    String,
> {
    let mut credentials = Vec::new();
    let mut notes = Vec::new();
    for spec in specs {
        let shape = || {
            format!(
                "--credential: `{spec}` is not HEADER@HOST=ENV, such as \
                 x-api-key@api.example.com=EXAMPLE_KEY"
            )
        };
        let (target, var) = spec.split_once('=').ok_or_else(shape)?;
        let (header, authority) = target.split_once('@').ok_or_else(shape)?;
        let header_ok = !header.is_empty()
            && header
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !host.ends_with(']') || authority.starts_with('[') => {
                (host, Some(port))
            }
            _ => (authority, None),
        };
        let host_ok = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'));
        let port_ok = port.is_none_or(|port| port.parse::<u16>().is_ok_and(|port| port > 0));
        if !header_ok || !host_ok || !port_ok || var.is_empty() {
            return Err(shape());
        }
        if env.contains_key(var) {
            return Err(format!(
                "--credential: `{var}` is also given to the program with --env; a \
                 credential is attached by the host and never seen by the program"
            ));
        }
        let value = std::env::var(var)
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("--credential: the environment variable `{var}` is not set"))?;
        credentials.push(weft_host::Credential::new(authority, header, value));
        notes.push(weft_journal::CredentialNote {
            authority: authority.to_ascii_lowercase(),
            header: header.to_ascii_lowercase(),
            env: var.to_string(),
        });
    }
    Ok((credentials, notes))
}

/// `wyrd replay`: read the journal, and the program to replay in place of the recorded
/// one if there is one.
fn replay_command(
    journal: &str,
    program: Option<&str>,
    compiled: bool,
    keys: &Keys,
    json: bool,
) -> Result<(String, i32)> {
    let bytes = std::fs::read(journal).with_context(|| format!("reading {journal}"))?;
    let source = match program {
        Some(file) => {
            Some(std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?)
        }
        None => None,
    };
    let program = program.zip(source.as_deref());
    let (report, failed) = replay_report(journal, &bytes, program, compiled, keys, json);
    Ok((report, i32::from(failed)))
}

/// Read `file` and report on its text: what most commands do.
fn on_source(
    file: &str,
    json: bool,
    report: fn(&str, &str, bool) -> (String, bool),
) -> Result<(String, i32)> {
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let (report, failed) = report(file, &source, json);
    Ok((report, i32::from(failed)))
}

/// What `wyrd check` reports of a source: the parser's diagnostics and, when the parse
/// is whole, the checker's, in the order of where they are, the checker's advice among
/// them (M33). The language server shows this list (M28.7): an editor tells advice from
/// a rejection by its severity.
pub(crate) fn diagnostics_of(source: &str) -> Vec<wyrd_syntax::Diagnostic> {
    let (mut diagnostics, checked) = checked_diagnostics(source);
    if let Some(checked) = checked {
        if !checked.advisories.is_empty() {
            diagnostics.extend(checked.advisories);
            diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
        }
    }
    diagnostics
}

/// The diagnostics that reject, and what the checker made of the module if it ran. Its
/// advice is in what it made (`advisories`), never in the list.
fn checked_diagnostics(
    source: &str,
) -> (Vec<wyrd_syntax::Diagnostic>, Option<wyrd_check::Checked>) {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    let checked = parsed.is_whole().then(|| check_module(&parsed.module));
    if let Some(checked) = &checked {
        diagnostics.extend(checked.diagnostics.iter().cloned());
    }
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    (diagnostics, checked)
}

/// `wyrd policy`: each policy in the files, its hash, and where each rule is held.
fn policy_command(files: &[String], json: bool) -> Result<(String, i32)> {
    let (report, failed) = policy::policy_report(&policy::read_files(files)?, json);
    Ok((report, i32::from(failed)))
}

/// `wyrd check`, held to the policies in `policy_files` as well, if any are named.
fn check_command(file: &str, policy_files: &[String], json: bool) -> Result<(String, i32)> {
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let held = match policy::load(&policy::read_files(policy_files)?, "wyrd.check.v0", json) {
        Ok(held) => held,
        Err(report) => return Ok((report, 1)),
    };
    let (report, failed) = check_report_under(file, &source, held.as_deref(), json);
    Ok((report, i32::from(failed)))
}

/// `wyrd fmt`: the canonical form printed, or with `--write` written back to the file,
/// comments kept (ADR-0030). A file that does not parse is reported, and not touched.
fn fmt_command(file: &str, write: bool, json: bool) -> Result<(String, i32)> {
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let parsed = parse(&source);
    if !write || parsed.has_errors() {
        let (report, failed) = fmt_report(file, &source, json);
        return Ok((report, i32::from(failed)));
    }
    let formatted = format_source(&parsed.module, &source);
    let changed = formatted != source;
    if changed {
        std::fs::write(file, formatted.as_bytes()).with_context(|| format!("writing {file}"))?;
    }
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.fmt.v0",
            "file": file,
            "formatted": formatted,
            "changed": changed,
            "written": changed,
            "diagnostics": [],
        });
        return Ok((value.to_string(), 0));
    }
    let said = if changed {
        format!("formatted {file}")
    } else {
        format!("{file}: already in canonical form")
    };
    Ok((said, 0))
}

/// `wyrd authors`.
fn authors_command(
    module: &str,
    entry: &str,
    by: Option<&str>,
    store: &str,
    json: bool,
) -> Result<(String, i32)> {
    let source = std::fs::read_to_string(module).with_context(|| format!("reading {module}"))?;
    let log = read_store(store)?;
    let (report, failed) = authors_report(module, &source, entry, by, log.as_deref(), json);
    Ok((report, i32::from(failed)))
}

/// The file a store directory keeps its log in.
fn store_log(dir: &str) -> std::path::PathBuf {
    Path::new(dir).join("store.wys")
}

/// A store's log, or `None` if there is no store there yet.
pub(crate) fn read_store(dir: &str) -> Result<Option<String>> {
    let path = store_log(dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// `wyrd admit`. The record is written before the module: a change never lands
/// without its admission on the record.
fn admit_command(
    module: &str,
    patch: Option<&str>,
    author: &str,
    instruction: Option<&str>,
    store: &str,
    policy_files: &[String],
    json: bool,
) -> Result<(String, i32)> {
    use std::io::Write as _;
    let held = match policy::load(&policy::read_files(policy_files)?, "wyrd.admit.v0", json) {
        Ok(held) => held,
        Err(report) => return Ok((report, 1)),
    };
    let policies = held.as_deref();
    let read =
        |path: &str| std::fs::read_to_string(path).with_context(|| format!("reading {path}"));
    let module_text = read(module)?;
    let patch_text = patch.map(read).transpose()?;
    let instruction_text = instruction.map(read).transpose()?;
    let author =
        wyrd_eval::Principal::parse(author).map_err(|why| anyhow::anyhow!("--author: {why}"))?;
    let log = read_store(store)?;
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let admitted = admit_report(
        &Admit {
            module_path: module,
            module: &module_text,
            patch: patch.zip(patch_text.as_deref()),
            author: &author,
            instruction: instruction.zip(instruction_text.as_deref()),
            store: log.as_deref(),
            at_ms,
            policies,
        },
        json,
    );
    if !admitted.failed {
        if let Some(lines) = &admitted.store {
            let log_path = store_log(store);
            std::fs::create_dir_all(store).with_context(|| format!("creating {store}"))?;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .with_context(|| format!("opening {}", log_path.display()))?;
            file.write_all(lines.as_bytes())
                .and_then(|()| file.flush())
                .with_context(|| format!("writing {}", log_path.display()))?;
        }
        if let Some(text) = &admitted.module {
            std::fs::write(module, text).with_context(|| format!("writing {module}"))?;
        }
    }
    Ok((admitted.report, i32::from(admitted.failed)))
}

/// `wyrd journal verify|show|redact|shred`.
fn journal_command(action: &JournalAction, json: bool) -> Result<(String, i32)> {
    let read =
        |journal: &String| std::fs::read(journal).with_context(|| format!("reading {journal}"));
    let (report, failed) = match action {
        JournalAction::Verify {
            journal,
            evidence,
            keys,
        } => verify_report(
            journal,
            &read(journal)?,
            evidence.as_deref().map(std::path::Path::new),
            &Keys::at(keys.as_deref()),
            json,
        ),
        JournalAction::Show { journal, keys } => {
            show_report(journal, &read(journal)?, &Keys::at(keys.as_deref()), json)
        }
        JournalAction::Redact {
            journal,
            drop_response_header,
            out,
        } => return redact_command(journal, drop_response_header, out, json),
        JournalAction::Shred {
            journal,
            act_as,
            authority,
            keys,
        } => shred_report(
            journal,
            &read(journal)?,
            act_as.as_deref(),
            authority.as_deref(),
            &Keys::at(keys.as_deref()),
            json,
        ),
    };
    Ok((report, i32::from(failed)))
}

/// `wyrd durable resume`.
fn durable_command(action: &DurableAction, json: bool) -> (String, i32) {
    let DurableAction::Resume {
        journal,
        again,
        compiled,
        keys,
    } = action;
    durable::resume_report(journal, *again, *compiled, &Keys::at(keys.as_deref()), json)
}

/// `wyrd why`: of the journal or the ledger named, or of the ledgers in `.wyrd/ledger`
/// where none is.
fn why_command(
    journal: Option<&str>,
    asked: Asked,
    store: &str,
    keys: &Keys,
    json: bool,
) -> Result<(String, i32)> {
    let log = read_store(store)?;
    let (report, failed) = match journal {
        Some(journal) => {
            let bytes = std::fs::read(journal).with_context(|| format!("reading {journal}"))?;
            why_report(journal, &bytes, asked, log.as_deref(), store, keys, json)
        }
        None => why::from_ledgers(Path::new(LEDGERS), asked, log.as_deref(), store, keys, json),
    };
    Ok((report, i32::from(failed)))
}

/// `wyrd journal redact`: a new file, never one that exists — a journal is evidence,
/// and nothing here replaces one.
fn redact_command(journal: &str, drop: &[String], out: &str, json: bool) -> Result<(String, i32)> {
    let bytes = std::fs::read(journal).with_context(|| format!("reading {journal}"))?;
    let refuse = |why: String| {
        let report = if json {
            serde_json::json!({
                "schema": "wyrd.journal.redact.v0",
                "journal": journal,
                "out": out,
                "ok": false,
                "refused": why,
            })
            .to_string()
        } else {
            format!("{out}: not written: {why}\n")
        };
        Ok((report, 1))
    };
    if std::path::Path::new(out) == std::path::Path::new(journal) {
        return refuse(
            "--out names the journal itself; redact writes a new journal beside it".to_string(),
        );
    }
    let file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return refuse(format!(
                "{out} exists already; redact never replaces a journal — choose another --out"
            ));
        }
        Err(error) => return Err(error).with_context(|| format!("creating {out}")),
    };
    let (report, failed) = redact_report(
        journal,
        &bytes,
        drop,
        out,
        std::io::BufWriter::new(file),
        json,
    );
    if failed {
        let _ = std::fs::remove_file(out); // nothing half-written is left behind
    }
    Ok((report, i32::from(failed)))
}

/// What `wyrd durable` does with a durable run's journal.
#[derive(Subcommand, Debug)]
pub enum DurableAction {
    /// Resume a durable run that stopped: run its program again, on the code its
    /// journal pins, answering every interaction the journal holds from it, then go on
    /// live in the same journal. Run it from the directory the run ran in.
    Resume {
        /// Path to the journal of a durable run.
        journal: String,
        /// Send again a request that was in flight when the run stopped, after checking
        /// that it did not arrive, or that arriving twice does no harm. A write in flight
        /// is made again without this: the same write twice leaves what one does.
        #[arg(long)]
        again: bool,
        /// Run the module's functions as compiled code (M20).
        #[arg(long)]
        compiled: bool,
        /// Where the run's key is kept (M35), in place of `.wyrd/keys`: a run that
        /// sealed payloads goes on only with its key.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
}

/// What `wyrd journal` does with a journal.
#[derive(Subcommand, Debug)]
pub enum JournalAction {
    /// Check every link of a journal's chain, and that it holds what it refers to.
    Verify {
        /// Path to a journal.
        journal: String,
        /// Hash each file the run cited as evidence again, looking for it under this
        /// directory as the run looked under its own: a file that is not what was cited
        /// fails the check, and one that is not there is reported missing.
        #[arg(long, value_name = "DIR")]
        evidence: Option<String>,
        /// Where the journal's key is kept (M35), in place of `.wyrd/keys`. The chain and
        /// the form of every record are checked without a key. With it, each sealed
        /// payload is also opened and held to its name.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
    /// Show what a recorded run was and did: its program, grants, interactions,
    /// and how it ended. Secret values are never shown.
    Show {
        /// Path to a journal.
        journal: String,
        /// Where the journal's key is kept (M35), in place of `.wyrd/keys`: with it, a
        /// result and an output that were sealed are shown.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
    /// Destroy the key a journal or a ledger is sealed under, and append a tombstone
    /// that says what was sealed, when its key was destroyed, by whom, and under what
    /// authority (§13.4, M35). The key file is overwritten and deleted. Afterwards what
    /// was sealed cannot be read, the record's chain still verifies, and a replay stops
    /// at the first sealed payload. A copy of the key file is not reached.
    Shred {
        /// Path to a journal or a ledger.
        journal: String,
        /// Who destroys the key: a principal chain, root first, as `wyrd run --as`
        /// takes one.
        #[arg(long = "as", value_name = "PRINCIPAL")]
        act_as: Option<String>,
        /// Under what authority: a request, a retention rule, an order, in your words.
        #[arg(long, value_name = "TEXT")]
        authority: Option<String>,
        /// Where the key is kept, in place of `.wyrd/keys`.
        #[arg(long, value_name = "DIR")]
        keys: Option<String>,
    },
    /// Write a copy fit to publish: the same run with the named response headers left
    /// out of every recorded response, its chain linked again, and its header naming
    /// the recording it came from. It replays as the recording does.
    Redact {
        /// Path to a journal.
        journal: String,
        /// A response header to leave out, in any case; repeat for more.
        #[arg(long = "drop-response-header", value_name = "NAME", required = true)]
        drop_response_header: Vec<String>,
        /// Where to write the copy. It must not exist.
        #[arg(long, value_name = "JOURNAL")]
        out: String,
    },
}

/// Execute a parsed [`Cli`], returning the text to print and a process exit code.
///
/// The exit code is `1` when a command surfaces error-severity diagnostics (so an
/// agent loop can branch on it), and `0` otherwise.
///
/// # Errors
///
/// Returns an error if a referenced file cannot be read.
pub fn run(cli: &Cli) -> Result<(String, i32)> {
    match &cli.command {
        Command::Version => Ok((version_report(cli.json), 0)),
        Command::Hash { file } => {
            let bytes = std::fs::read(file).with_context(|| format!("reading {file}"))?;
            Ok((hash_report(file, &bytes, cli.json), 0))
        }
        Command::Tokens { file } => on_source(file, cli.json, tokens_report),
        Command::Parse { file } => on_source(file, cli.json, parse_report),
        Command::Fmt { file, write } => fmt_command(file, *write, cli.json),
        Command::Elaborate { file } => on_source(file, cli.json, elaborate_report),
        Command::Defs { file } => on_source(file, cli.json, defs_report),
        Command::Run(args) => run_command(args, cli.json),
        Command::Audit(args) => audit_command(args, cli.json),
        Command::Session(args) => {
            // The session streams its answers itself; nothing is left to print after.
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            let code = session_command(args, &mut stdin.lock(), &mut stdout.lock())?;
            Ok((String::new(), code))
        }
        Command::Lsp => {
            // So does the language server: its output is the protocol's.
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            let code = lsp::serve(&mut stdin.lock(), &mut stdout.lock())?;
            Ok((String::new(), code))
        }
        Command::Replay {
            journal,
            program,
            compiled,
            keys,
        } => replay_command(
            journal,
            program.as_deref(),
            *compiled,
            &Keys::at(keys.as_deref()),
            cli.json,
        ),
        Command::Journal { action } => journal_command(action, cli.json),
        Command::Durable { action } => Ok(durable_command(action, cli.json)),
        Command::Why {
            journal,
            output,
            event,
            result,
            store,
            keys,
        } => {
            let asked = match (output, event) {
                (Some(path), _) => Asked::Output(path),
                (None, Some(index)) => Asked::Event(*index),
                (None, None) if *result => Asked::Result,
                (None, None) => unreachable!("clap requires one of --output, --event, --result"),
            };
            let keys = Keys::at(keys.as_deref());
            why_command(journal.as_deref(), asked, store, &keys, cli.json)
        }
        Command::Admit {
            module,
            patch,
            author,
            policy,
            instruction,
            store,
        } => admit_command(
            module,
            patch.as_deref(),
            author,
            instruction.as_deref(),
            store,
            policy,
            cli.json,
        ),
        Command::Authors {
            module,
            entry,
            by,
            store,
        } => authors_command(module, entry, by.as_deref(), store, cli.json),
        Command::Bench => Ok(bench_report(cli.json)),
        Command::Holes { file } => on_source(file, cli.json, holes_report),
        Command::Effects { file } => on_source(file, cli.json, effects_report),
        Command::Check { file, policy } => check_command(file, policy, cli.json),
        Command::Policy { files } => policy_command(files, cli.json),
        Command::Verify { file } => on_source(file, cli.json, obligations_report),
        Command::Test { file, cases, seed } => {
            let source =
                std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            Ok(test_report(file, &source, *cases, *seed, cli.json))
        }
        Command::Build { file } => on_source(file, cli.json, build_report),
    }
}

/// Check a file: every diagnostic the front-end and checker produce, in source order.
///
/// A tree the parser had to patch around is not checked — that would add diagnostics
/// about code that is not really there — so those parse errors are reported alone. A
/// habit the parser read as the Wyrd form it means leaves a whole tree, which is.
///
/// The report says how much of the program was typed (§11.1): the expressions whose
/// type the checker knows, of all there are. The rest are checked as they run. It is a
/// count, not a proof: a declared type is not enforced on a value the checker cannot
/// see the type of.
///
/// Advice (M33, §11.3) is reported after the diagnostics, as warnings: where a value's
/// declared labels pass a bound a signature states. It rejects nothing, so it does not
/// make the check fail; in JSON it is under `advisories`, a key that is there only when
/// there is some.
///
/// Returns the report and whether any diagnostic that rejects was produced.
#[must_use]
pub fn check_report(path: &str, source: &str, json: bool) -> (String, bool) {
    check_report_under(path, source, None, json)
}

/// `wyrd check`, holding the module to `policies` as well (M29): a function whose row
/// holds an effect a policy denies outright is a `W7002`.
#[must_use]
pub fn check_report_under(
    path: &str,
    source: &str,
    policies: Option<&wyrd_check::policy::Policies>,
    json: bool,
) -> (String, bool) {
    let (mut diagnostics, checked) = checked_diagnostics(source);
    if let (Some(policies), Some(checked)) = (policies, &checked) {
        diagnostics.extend(policy::denied_diagnostics(
            &parse(source).module,
            checked,
            policies,
        ));
        diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    }
    let with_repair = diagnostics.iter().filter(|d| d.repair.is_some()).count();
    let failed = !diagnostics.is_empty();
    // Advice rejects nothing: it is reported, and the check does not fail for it.
    let advisories: &[wyrd_syntax::Diagnostic] = checked
        .as_ref()
        .map_or(&[], |checked| checked.advisories.as_slice());
    // How much was typed, where the checker ran: (expressions, of them known).
    let coverage = checked.as_ref().map(|checked| {
        let expressions: usize = checked.typed.iter().map(|t| t.expressions).sum();
        let known: usize = checked.typed.iter().map(|t| t.typed).sum();
        (expressions, known)
    });
    if json {
        let counted = match (&checked, coverage) {
            (Some(checked), Some((expressions, known))) => serde_json::json!({
                "expressions": expressions,
                "typed": known,
                "at_run_time": expressions - known,
                "functions": checked.typed,
            }),
            _ => serde_json::Value::Null,
        };
        let mut value = serde_json::json!({
            "schema": "wyrd.check.v0",
            "file": path,
            "ok": !failed,
            "diagnostics": diagnostics,
            "with_repair": with_repair,
            "types": counted,
        });
        // There only when there is advice, so a report with none is what it was.
        if !advisories.is_empty() {
            value["advisories"] = serde_json::json!(advisories);
        }
        return (value.to_string(), failed);
    }
    let summary = match coverage {
        Some((expressions, known)) if expressions > 0 && known == expressions => {
            format!(
                "types: {known} of {expressions} expressions typed
"
            )
        }
        Some((expressions, known)) if expressions > 0 => format!(
            "types: {known} of {expressions} expressions typed; the rest are checked as they run
"
        ),
        _ => String::new(),
    };
    if !failed && advisories.is_empty() {
        return (
            format!(
                "{path}: ok, no diagnostics
{summary}"
            ),
            false,
        );
    }
    let mut out = String::new();
    for diag in diagnostics.iter().chain(advisories) {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    let said = if failed {
        format!(
            "{} ({with_repair} with a machine-applicable repair)",
            count(diagnostics.len(), "diagnostic")
        )
    } else {
        "ok, nothing rejected".to_string()
    };
    let advice = if advisories.is_empty() {
        String::new()
    } else {
        let repairs = advisories.iter().filter(|d| d.repair.is_some()).count();
        format!(
            "; advice at {} ({repairs} with a machine-applicable repair)",
            count(advisories.len(), "place")
        )
    };
    let _ = writeln!(out, "\n{path}: {said}{advice}");
    out.push_str(&summary);
    (out, failed)
}

/// Render version/phase info.
#[must_use]
pub fn version_report(json: bool) -> String {
    if json {
        serde_json::json!({
            "schema": "wyrd.version.v0",
            "name": "wyrd",
            "version": VERSION,
            "phase": PHASE,
        })
        .to_string()
    } else {
        format!("wyrd {VERSION}\n{PHASE}")
    }
}

/// Render the content hash of some bytes read from `path`.
#[must_use]
pub fn hash_report(path: &str, bytes: &[u8], json: bool) -> String {
    let hash = ContentHash::of(bytes);
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path);
    if json {
        serde_json::json!({
            "schema": "wyrd.hash.v0",
            "file": path,
            "algorithm": "blake3",
            "hash": hash.to_hex(),
            "short": hash.short(),
            "bytes": bytes.len(),
        })
        .to_string()
    } else {
        format!(
            "{short}  {name}  ({n} bytes)\nblake3:{hash}",
            short = hash.short(),
            n = bytes.len(),
        )
    }
}

/// Render the token stream and diagnostics for `source`.
///
/// Returns the report and whether any error-severity diagnostic was produced.
#[must_use]
pub fn tokens_report(path: &str, source: &str, json: bool) -> (String, bool) {
    use std::fmt::Write as _;
    let lexed = lex(source);
    let had_errors = lexed.has_errors();

    if json {
        let tokens: Vec<_> = lexed
            .tokens
            .iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| {
                serde_json::json!({
                    "label": t.kind.label(),
                    "text": t.span.slice(source),
                    "span": { "start": t.span.start, "end": t.span.end },
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.tokens.v0",
            "file": path,
            "tokens": tokens,
            "diagnostics": lexed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for tok in &lexed.tokens {
        if tok.kind == TokenKind::Eof {
            continue;
        }
        let at = tok.span.locate(source);
        let text = tok.span.slice(source);
        let _ = writeln!(
            out,
            "{:>4}:{:<3} {:<12} {}",
            at.line,
            at.col,
            tok.kind.label(),
            text
        );
    }
    let token_count = lexed.tokens.len().saturating_sub(1); // exclude EOF
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(token_count, "token"),
        count(lexed.diagnostics.len(), "diagnostic")
    );
    for diag in &lexed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// Parse `source` into a module AST and render it (human outline or `--json` tree).
///
/// Returns the report and whether any diagnostic was produced.
#[must_use]
pub fn parse_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let had_errors = parsed.has_errors();

    if json {
        let value = serde_json::json!({
            "schema": "wyrd.parse.v0",
            "file": path,
            "module": parsed.module,
            "diagnostics": parsed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    let _ = writeln!(out, "module {}", parsed.module.name.dotted());
    for item in &parsed.module.items {
        let _ = writeln!(out, "  {}", outline_item(item));
    }
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(parsed.module.items.len(), "item"),
        count(parsed.diagnostics.len(), "diagnostic")
    );
    for diag in &parsed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// `2 fields`, `1 method` — count with a naively pluralized noun.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Render `source` in canonical form (§6.1).
///
/// On a clean parse the result is the canonical source (and `--json` reports whether
/// it differed from the input). If the file does not parse, canonicalizing it would
/// be lossy, so the diagnostics are reported instead and nothing is reformatted.
#[must_use]
pub fn fmt_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.fmt.v0",
                "file": path,
                "formatted": serde_json::Value::Null,
                "changed": false,
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not formatted — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    // The source's comments, woven back in beside the tree (ADR-0030).
    let formatted = format_source(&parsed.module, source);
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.fmt.v0",
            "file": path,
            "formatted": formatted,
            "changed": formatted != source,
            "diagnostics": [],
        });
        return (value.to_string(), false);
    }
    (formatted, false)
}

/// Print a program as it runs: its canonical form with each grant context written out
/// as the explicit arguments it stands for (§9.4). A program that does not check is not
/// elaborated — what it would run is not defined — and its diagnostics are reported.
///
/// Returns the report and whether it was refused.
#[must_use]
pub fn elaborate_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    diagnostics.extend(wyrd_check::check_module(&parsed.module).diagnostics);
    if !diagnostics.is_empty() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.elaborate.v0",
                "file": path,
                "elaborated": serde_json::Value::Null,
                "changed": false,
                "diagnostics": diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not elaborated — the program was rejected:\n");
        for diag in &diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }
    let elaborated = wyrd_check::elaborate(&parsed.module);
    let text = format_module(&elaborated);
    if json {
        let value = serde_json::json!({
            "schema": "wyrd.elaborate.v0",
            "file": path,
            "elaborated": text,
            "changed": text != format_module(&parsed.module),
            "diagnostics": [],
        });
        return (value.to_string(), false);
    }
    (text, false)
}

/// List each definition's content hash (§6.2), ingesting them into an append-only
/// store to demonstrate content-addressed deduplication.
#[must_use]
pub fn defs_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let had_errors = parsed.has_errors();

    let mut store = Store::new();
    let mut rows: Vec<(String, String, ContentHash)> = Vec::new();
    for item in parsed.module.items.iter().filter(|i| i.is_definition()) {
        let bytes = format_item(&erase_locals(item), 0);
        let hash = store.put(bytes.as_bytes());
        let name = item.name().unwrap_or("_").to_string();
        rows.push((item.kind().to_string(), name, hash));
    }

    if json {
        let definitions: Vec<_> = rows
            .iter()
            .map(|(kind, name, hash)| {
                serde_json::json!({
                    "kind": kind,
                    "name": name,
                    "hash": hash.to_hex(),
                    "short": hash.short(),
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.defs.v0",
            "file": path,
            "definitions": definitions,
            "store": { "objects": store.len() },
            "diagnostics": parsed.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for (kind, name, hash) in &rows {
        let _ = writeln!(out, "{}  {kind} {name}", hash.short());
    }
    let _ = writeln!(
        out,
        "\n{}, store: {}",
        count(rows.len(), "definition"),
        count(store.len(), "object")
    );
    for diag in &parsed.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// Enumerate the module's **holes** — declared-but-unimplemented definitions
/// (`= ???`) — with their obligations (§6.6).
///
/// This is the native surface for specification-first delegation: a planner writes
/// signatures, an implementing agent fills the holes, and the hole *is* the task
/// specification. Each entry carries what a fill must satisfy — the signature, the
/// effect row it may use, and the contract clauses it must maintain — so the bounds
/// are known *before* review rather than after.
#[must_use]
pub fn holes_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.holes.v0",
                "file": path,
                "holes": [],
                "in_bodies": [],
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not analyzed — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    let checked = check_module(&parsed.module);
    let mut holes = Vec::new();
    for item in &parsed.module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        if !matches!(body, FnBody::Hole { .. }) {
            continue;
        }
        let row = checked
            .effects_of(&sig.name.text)
            .map(wyrd_check::EffectRow::to_vec)
            .unwrap_or_default();
        let at = sig.span.locate(source);
        holes.push((sig, row, at));
    }
    let (inside, inside_text) = body_holes(&checked, source);

    if json {
        let entries: Vec<_> = holes
            .iter()
            .map(|(sig, row, at)| {
                serde_json::json!({
                    "name": sig.name.text,
                    // The rendered signature is the specification a fill must meet.
                    "signature": format_item(
                        &Item::Fn {
                            sig: (*sig).clone(),
                            body: FnBody::Signature,
                            span: sig.span,
                        },
                        0,
                    ),
                    "effects": row,
                    "effects_declared": sig.is_effect_annotated(),
                    "requires": sig.requires.len(),
                    "ensures": sig.ensures.len(),
                    "line": at.line,
                    "column": at.col,
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.holes.v0",
            "file": path,
            "holes": entries,
            "in_bodies": inside,
            "diagnostics": checked.diagnostics,
        });
        return (value.to_string(), checked.has_errors());
    }

    let mut out = String::new();
    for (sig, row, at) in &holes {
        let _ = writeln!(out, "{}:{}  fn {}", at.line, at.col, sig.name.text);
        let effects = if row.is_empty() {
            "(none)".to_string()
        } else {
            row.join(", ")
        };
        let origin = if sig.is_effect_annotated() {
            "declared"
        } else {
            "inferred"
        };
        let _ = writeln!(out, "    effects: {effects}  ({origin})");
        if !sig.requires.is_empty() || !sig.ensures.is_empty() {
            let _ = writeln!(
                out,
                "    contracts: {} requires, {} ensures",
                sig.requires.len(),
                sig.ensures.len()
            );
        }
    }
    out.push_str(&inside_text);
    let _ = writeln!(out, "\n{}", count(holes.len() + inside.len(), "open hole"));
    for diag in &checked.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, checked.has_errors())
}

/// The holes inside bodies (`???`, M26), as `wyrd holes` lists them: an entry each for
/// JSON, and the lines of text. Each says where it is, the case it stands for when it is
/// a whole arm, what a fill gives back where the checker knows it, and what a fill may
/// do: the row of the function it is in.
fn body_holes(checked: &wyrd_check::Checked, source: &str) -> (Vec<serde_json::Value>, String) {
    let mut entries = Vec::new();
    let mut text = String::new();
    for hole in &checked.holes {
        let row = checked
            .effects_of(&hole.definition)
            .map(wyrd_check::EffectRow::to_vec)
            .unwrap_or_default();
        let at = hole.span.locate(source);
        let mut line = format!("{}:{}  ??? in fn {}", at.line, at.col, hole.definition);
        if let Some(case) = &hole.case {
            let _ = write!(line, ", the arm for `{case}`");
        }
        if let Some(wants) = &hole.wants {
            let _ = write!(line, ", giving back `{wants}`");
        }
        let effects = if row.is_empty() {
            "(none)".to_string()
        } else {
            row.join(", ")
        };
        let _ = writeln!(text, "{line}\n    effects: {effects}  (the function's)");
        entries.push(serde_json::json!({
            "function": hole.definition,
            "case": hole.case,
            "wants": hole.wants,
            "effects": row,
            "line": at.line,
            "column": at.col,
        }));
    }
    (entries, text)
}

/// Run `WyrdBench` and report its two numbers (§7.1, §18 G9).
///
/// The exit code is `1` when repair coverage falls below the published floor, so the
/// gate fails a build rather than only printing a smaller number.
#[must_use]
pub fn bench_report(json: bool) -> (String, i32) {
    let report = wyrd_bench::run_bench();
    let failed = i32::from(!report.meets_floor());

    if json {
        let value = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
        return (value.to_string(), failed);
    }

    let mut out = String::new();
    for task in &report.tasks {
        let status = if task.converged { "ok  " } else { "FAIL" };
        let _ = writeln!(
            out,
            "{status}  {:<34} {:>2} diag  {:>2} round(s)  {}",
            task.name, task.initial_diagnostics, task.rounds, task.description
        );
    }
    let _ = writeln!(
        out,
        "
repair coverage:     {:.1}%  ({}/{} diagnostics carry a repair; floor {:.0}%)",
        report.repair_coverage * 100.0,
        report.diagnostics_with_repair,
        report.diagnostics_total,
        report.repair_coverage_floor * 100.0,
    );
    let _ = writeln!(
        out,
        "repair convergence:  {:.1}%  (broken tasks fixed by the compiler's own repairs)",
        report.repair_convergence * 100.0,
    );
    let _ = writeln!(
        out,
        "tasks converged:     {}/{}",
        report.converged, report.total
    );
    let _ = writeln!(
        out,
        "
measures: {}
does NOT measure: {}",
        report.measures, report.does_not_measure
    );
    if failed == 1 {
        let _ = writeln!(
            out,
            "
GATE FAILED: repair coverage is below the published floor."
        );
    }
    (out, failed)
}

/// Report each function's effect row — declared where annotated, inferred otherwise
/// (§9.3) — plus any resolver/checker diagnostics.
#[must_use]
pub fn effects_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    // Parse errors mean the tree is partial; report them rather than checking a
    // fragment and implying the rows are meaningful.
    if parsed.has_errors() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.effects.v0",
                "file": path,
                "functions": [],
                "diagnostics": parsed.diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::from("not checked — file has parse errors:\n");
        for diag in &parsed.diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return (out, true);
    }

    let checked = check_module(&parsed.module);
    let had_errors = checked.has_errors();

    if json {
        let functions: Vec<_> = checked
            .functions
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "effects": f.row,
                    "source": f.source,
                })
            })
            .collect();
        let value = serde_json::json!({
            "schema": "wyrd.effects.v0",
            "file": path,
            "functions": functions,
            "diagnostics": checked.diagnostics,
        });
        return (value.to_string(), had_errors);
    }

    let mut out = String::new();
    for f in &checked.functions {
        let row = f.row.to_vec();
        let rendered = if row.is_empty() {
            "{}".to_string()
        } else {
            format!("{{ {} }}", row.join(", "))
        };
        let marker = match f.source {
            wyrd_check::EffectSource::Declared => "declared",
            wyrd_check::EffectSource::Inferred => "inferred",
        };
        let _ = writeln!(out, "fn {:<16} uses {rendered}  ({marker})", f.name);
    }
    let _ = writeln!(
        out,
        "\n{}, {}",
        count(checked.functions.len(), "function"),
        count(checked.diagnostics.len(), "diagnostic")
    );
    for diag in &checked.diagnostics {
        out.push_str(&diag.render(source));
        out.push('\n');
    }
    (out, had_errors)
}

/// The default step budget for `wyrd run`: the interpreter's own.
pub const DEFAULT_MAX_STEPS: u64 = wyrd_eval::DEFAULT_STEP_LIMIT;

/// How `wyrd run` runs a program.
#[derive(Clone, Debug)]
pub struct RunOptions<'a> {
    /// The function to call.
    pub entry: &'a str,
    /// Seed for the default `random` handler, so a run is reproducible (§13.2).
    pub seed: u64,
    /// The run's budget of evaluation steps.
    pub max_steps: u64,
    /// What the operator granted the run (§9.4): nothing, unless they say otherwise.
    pub grants: Grants,
    /// The environment variables the operator named, each with the value they gave it,
    /// or `None` to pass the real one through. The program sees no others (§13.8).
    pub env: BTreeMap<String, Option<String>>,
    /// Whether `clock.now()` reads the real clock rather than the virtual one.
    pub real_clock: bool,
    /// Where to journal the run, if anywhere (§13).
    pub record: Option<std::path::PathBuf>,
    /// Where to journal the run as a preview, if it is one: its observations made, its
    /// acts recorded and not performed.
    pub preview: Option<std::path::PathBuf>,
    /// Who the run acts as (§9.5).
    pub principal: wyrd_eval::Principal,
    /// The credentials the host attaches, by name only: which header, for which
    /// service, read from which variable — never a value.
    pub credentials: Vec<weft_journal::CredentialNote>,
    /// Whether the module's integer core runs as native code (M20): how many of its
    /// functions compiled, of how many. `None` interprets everything.
    pub compiled: Option<(usize, usize)>,
    /// Whether the run is durable (M22): its journal synced as it is written, each act
    /// written down before it is made, so it can be resumed where it stops.
    pub durable: bool,
    /// Where the run's T0 ledger goes (M28), if anywhere: beneath every other host, it
    /// writes down what reached the world.
    pub ledger: Option<LedgerAt>,
    /// The policies the run is held to (M29), if any.
    pub policies: Option<std::sync::Arc<wyrd_check::policy::Policies>>,
    /// The operator's labels and clearances (M31), if any.
    pub labels: Option<std::sync::Arc<wyrd_eval::labels::Rules>>,
    /// Where the run's key is kept (M35), if anywhere: a run that records a payload
    /// carrying a label seals it under a key made for the run, and one given nowhere to
    /// keep a key stops at the first such payload instead of writing it down.
    pub keys: Option<Keys>,
}

impl<'a> RunOptions<'a> {
    /// A run of `entry` with nothing granted, an empty environment, and the virtual
    /// clock, acting as the operator.
    #[must_use]
    pub fn new(entry: &'a str) -> Self {
        RunOptions {
            entry,
            seed: 0,
            max_steps: DEFAULT_MAX_STEPS,
            grants: Grants::default(),
            env: BTreeMap::new(),
            real_clock: false,
            record: None,
            preview: None,
            principal: wyrd_eval::operator(),
            credentials: Vec::new(),
            compiled: None,
            durable: false,
            ledger: None,
            policies: None,
            labels: None,
            keys: None,
        }
    }

    /// The same options for one run: with a key of its own to make, in the same key
    /// directory (M35). Options used for two runs never seal both under one key.
    fn for_one_run(&self) -> Self {
        RunOptions {
            keys: self.keys.as_ref().map(Keys::fresh),
            ..self.clone()
        }
    }

    /// Act as the principal `--as` names, if it names one.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with the chain.
    pub fn acting_as(mut self, chain: Option<&str>) -> Result<Self, String> {
        if let Some(chain) = chain {
            self.principal =
                wyrd_eval::Principal::parse(chain).map_err(|why| format!("--as: {why}"))?;
        }
        Ok(self)
    }

    /// Add the `--grant` and `--env` flags, as the operator wrote them.
    ///
    /// # Errors
    ///
    /// Returns a message naming the first flag that is not well-formed.
    pub fn with_flags(mut self, grants: &[String], env: &[String]) -> Result<Self, String> {
        self.grants = Grants::parse(grants).map_err(|why| format!("--grant: {why}"))?;
        for spec in env {
            let (name, value) = match spec.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (spec.as_str(), None),
            };
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err(format!(
                    "--env: `{spec}` does not name a variable: write `NAME` or `NAME=VALUE`"
                ));
            }
            self.env.insert(name.to_string(), value);
        }
        Ok(self)
    }
}

/// What every report of a run carries: what was run, and what it ran under. The
/// environment is reported by name only — a value may be a secret.
fn run_facts(
    path: &str,
    options: &RunOptions,
    status: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let clock = if options.real_clock {
        "real"
    } else {
        "virtual"
    };
    let facts = serde_json::json!({
        "schema": "wyrd.run.v0",
        "file": path,
        "entry": options.entry,
        "status": status,
        "seed": options.seed,
        "max_steps": options.max_steps,
        "grants": options.grants.written,
        "env": options.env.keys().collect::<Vec<_>>(),
        "clock": clock,
        "principal": options.principal.to_string(),
        "credentials": options.credentials,
        "diagnostics": [],
    });
    let mut facts = facts;
    if let Some((native, functions)) = options.compiled {
        facts["compiled"] = serde_json::json!({ "native": native, "functions": functions });
    }
    if let Some(policies) = &options.policies {
        facts["policies"] = policy::notes_json(&policies.notes());
    }
    if let Some(rules) = &options.labels {
        facts["labels"] = serde_json::json!({
            "labels": rules.sources_written(),
            "clearances": rules.clearances_written(),
        });
    }
    match facts {
        serde_json::Value::Object(map) => map,
        _ => unreachable!("an object literal is an object"),
    }
}

/// Run a program: parse, **check**, then evaluate (§9.3), reaching the world through
/// `host` only as far as `options.grants` allows (§9.4).
///
/// Checking first is not a convenience — the interpreter's one-shot resumption is only
/// sound because `wyrd-check` has already rejected non-affine handler arms, so running
/// unchecked code would be running code whose reasoning no longer applies (§9.7).
///
/// Returns the report and whether the run failed.
#[must_use]
pub fn run_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    host: &mut (dyn Host + Send),
    json: bool,
) -> (String, bool) {
    // Each run has a key of its own, shared by its journal and its ledger (M35).
    let options = &options.for_one_run();
    let (parsed, effect_bound) = match preflight(path, source, options, json) {
        Ok(ready) => ready,
        Err(refused) => return refused,
    };
    let config = wyrd_eval::RunConfig {
        seed: options.seed,
        step_limit: options.max_steps,
        effect_bound,
        grants: options.grants.clone(),
        env: options.env.clone(),
        real_clock: options.real_clock,
        principal: options.principal.clone(),
        compile: options
            .compiled
            .map(|_| wyrd_native::tiered as wyrd_eval::Compile),
        policies: options.policies.clone(),
        labels: options.labels.clone(),
        ..wyrd_eval::RunConfig::default()
    };
    // The ledger is beneath every other host, so it writes down what reached the world:
    // a preview's acts, which the preview answers itself, never reach it (M28).
    let Some(at) = &options.ledger else {
        return match run_on(path, source, &parsed, options, config, host, json) {
            Ok(ran) => ran_report(path, source, options, &ran, None, json),
            Err(refused) => refused,
        };
    };
    let (ledger_path, file) = match ledger::open(at) {
        Ok(opened) => opened,
        Err(problem) => return not_recorded(path, options, &problem, json),
    };
    let recording =
        journal::recording(path, source, &parsed.module, options, config.clock_start_ms);
    let out = durable::JournalFile::new(file, false);
    let began = if options.preview.is_some() {
        weft_journal::Recorder::ledger_of_preview(&mut *host, out, recording)
    } else {
        weft_journal::Recorder::ledger(&mut *host, out, recording)
    };
    let mut ledger = match began {
        Ok(ledger) => keys::lend(ledger, options.keys.as_ref()),
        Err(e) => {
            let problem = format!(
                "could not write the ledger `{}`: {e}",
                ledger_path.display()
            );
            return not_recorded(path, options, &problem, json);
        }
    };
    let ran = match run_on(path, source, &parsed, options, config, &mut ledger, json) {
        Ok(ran) => ran,
        Err(refused) => return refused,
    };
    match ledger.finish(&ran.outcome) {
        Ok((_, summary)) => ran_report(
            path,
            source,
            options,
            &ran,
            Some((&ledger_path, &summary)),
            json,
        ),
        // The run was made, so the report says how it went, and that its ledger is not
        // whole.
        Err(e) => {
            let (report, _) = ran_report(path, source, options, &ran, None, json);
            let problem = e.to_string();
            (
                ledger::unfinished(report, json, &ledger_path, &problem),
                true,
            )
        }
    }
}

/// What a run came to: its outcome, the journal it was recorded to, if it was, what its
/// model calls came to, and what it declassified.
struct Ran<'o> {
    outcome: Result<wyrd_eval::Run, wyrd_eval::RuntimeError>,
    recorded: Option<(&'o Path, weft_journal::RecordSummary)>,
    models: ModelUse,
    declassified: spend::Declassified,
}

/// Run a checked program on `host`, recording it if it is to be recorded. A preview is
/// journaled like a recording; what differs is what the host does. Gives what it came
/// to, or the report of why it was not recorded.
fn run_on<'o>(
    path: &str,
    source: &str,
    parsed: &wyrd_syntax::Parsed,
    options: &'o RunOptions,
    config: wyrd_eval::RunConfig,
    host: &mut (dyn Host + Send),
    json: bool,
) -> Result<Ran<'o>, (String, bool)> {
    let mut host = spend::Counted::new(host);
    let (outcome, recorded) = match options.preview.as_ref().or(options.record.as_ref()) {
        None => (
            wyrd_eval::run_in_world(&parsed.module, options.entry, config, &mut host),
            None,
        ),
        Some(journal) => {
            let recording = journal::record_run(
                path,
                source,
                &parsed.module,
                options,
                config,
                &mut host,
                journal,
            );
            match recording {
                Ok((outcome, summary)) => (outcome, Some((journal.as_path(), summary))),
                Err(problem) => return Err(not_recorded(path, options, &problem, json)),
            }
        }
    };
    Ok(Ran {
        outcome,
        recorded,
        models: host.models,
        declassified: host.declassified,
    })
}

/// The report of a run: how it ended, what its model calls came to, and the journal and
/// ledger it was written to.
fn ran_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    ran: &Ran,
    ledger: Option<(&Path, &weft_journal::RecordSummary)>,
    json: bool,
) -> (String, bool) {
    let (report, failed) = outcome_report(path, source, options, &ran.outcome, json);
    let report = with_models(report, json, &ran.models);
    let report = with_declassified(report, json, &ran.declassified);
    let report = match &ran.recorded {
        None => report,
        Some((journal, summary)) if options.preview.is_some() => {
            preview::with_preview(report, json, journal, summary)
        }
        Some((journal, summary)) => with_journal(report, json, journal, summary),
    };
    let report = match ledger {
        None => report,
        Some((ledger, summary)) => ledger::with_ledger(report, json, ledger, summary),
    };
    (keys::with_key(report, json, options.keys.as_ref()), failed)
}

/// The report of a run whose journal could not be written.
pub(crate) fn not_recorded(
    path: &str,
    options: &RunOptions,
    problem: &str,
    json: bool,
) -> (String, bool) {
    let report = if json {
        let mut facts = run_facts(path, options, "error");
        facts.insert("error".into(), problem.into());
        serde_json::Value::Object(facts).to_string()
    } else {
        format!("not recorded: {problem}\n")
    };
    // Where the journal could not be written because the run's key could not be kept,
    // the flag that names another place for one (M35).
    (keys::with_key(report, json, options.keys.as_ref()), true)
}

/// A program ready to run: parsed, and the effect row that bounds what it may do.
pub(crate) type Ready = (wyrd_syntax::Parsed, Option<BTreeSet<String>>);

/// What every run goes through before it starts, wherever it is made: the program
/// parsed and checked, the entry point's capabilities granted (default deny), a durable
/// function only in a durable run. Gives the module and the row that bounds the run, or
/// the report of why it does not start.
pub(crate) fn preflight(
    path: &str,
    source: &str,
    options: &RunOptions,
    json: bool,
) -> Result<Ready, (String, bool)> {
    let entry = options.entry;
    let parsed = parse(source);
    let checked = wyrd_check::check_module(&parsed.module);
    let mut diagnostics = parsed.diagnostics.clone();
    diagnostics.extend(checked.diagnostics.iter().cloned());

    if !diagnostics.is_empty() {
        if json {
            let value = serde_json::json!({
                "schema": "wyrd.run.v0",
                "file": path,
                "entry": entry,
                "status": "rejected",
                "diagnostics": diagnostics,
            });
            return Err((value.to_string(), true));
        }
        let mut out = String::from("not run — the program was rejected:\n");
        for diag in &diagnostics {
            out.push_str(&diag.render(source));
            out.push('\n');
        }
        return Err((out, true));
    }

    // Default deny: an entry point that asks for a capability no grant supplies does
    // not start.
    let missing = wyrd_eval::ungranted(&parsed.module, entry, &options.grants);
    if !missing.is_empty() {
        let report = refusal_report(path, source, &parsed.module, options, &missing, json);
        return Err((report, true));
    }

    // A policy refuses a run before it starts when its grants or principal break a
    // `require`, or its entry row holds an effect a `deny effect` names (M29).
    if let Some(policies) = &options.policies {
        let facts = wyrd_eval::policy::run_facts(&options.grants, &options.principal);
        let refused = policies.refuse_run(&facts, &policy::row_of(&checked, entry));
        if !refused.is_empty() {
            let report = policy::refusal_report(
                run_facts(path, options, "refused"),
                &refused,
                &options.grants.written,
                json,
            );
            return Err((report, true));
        }
    }

    // A durable function runs only in a durable run (§13.5): one with a journal it can
    // be resumed from. A preview makes no act, so there is nothing in it to resume.
    if !options.durable && options.preview.is_none() {
        if let Some(function) = durable::durable_reached(&parsed.module, entry) {
            return Err((durable::not_durable(path, options, function, json), true));
        }
    }

    // The entry point's row bounds the run: the interpreter refuses an effect outside
    // it, so what `wyrd effects` reports is what the run may do.
    let effect_bound = checked
        .effects_of(entry)
        .map(|row| row.to_vec().into_iter().collect());
    Ok((parsed, effect_bound))
}

/// Add to a run's report what its model calls came to, if it made any: a run that
/// finished and one that was stopped both spent what they spent.
pub(crate) fn with_models(report: String, json: bool, models: &ModelUse) -> String {
    if models.calls == 0 {
        return report;
    }
    if json {
        if let Ok(serde_json::Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert("models".into(), models.json());
            return serde_json::Value::Object(facts).to_string();
        }
        return report;
    }
    format!("{report}{}\n", models.line())
}

/// Add to a run's report what it declassified, if it declassified anything (M32): a
/// run that finished and one that was stopped both took off what they took off.
fn with_declassified(report: String, json: bool, declassified: &spend::Declassified) -> String {
    if declassified.count == 0 {
        return report;
    }
    if json {
        if let Ok(serde_json::Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert("declassified".into(), declassified.json());
            return serde_json::Value::Object(facts).to_string();
        }
        return report;
    }
    format!("{report}{}\n", declassified.line())
}

/// Add to a run's report the journal it was recorded to.
pub(crate) fn with_journal(
    report: String,
    json: bool,
    journal: &Path,
    summary: &weft_journal::RecordSummary,
) -> String {
    if json {
        if let Ok(serde_json::Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert("journal".into(), journal::recorded_json(journal, summary));
            return serde_json::Value::Object(facts).to_string();
        }
        return report;
    }
    format!("{report}{}\n", journal::recorded_line(journal, summary))
}

/// `wyrd build`: the module checked, then its integer core compiled — which functions
/// compiled to native code, and why each other one did not (`wyrd.build.v0`).
fn build_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let (checked, failed) = check_report(path, source, json);
    if failed {
        return (checked, true);
    }
    let parsed = parse(source);
    let native = match wyrd_native::compile(&parsed.module) {
        Ok(native) => native,
        Err(why) => {
            let report = if json {
                serde_json::json!({"schema": "wyrd.build.v0", "file": path, "error": why})
                    .to_string()
            } else {
                format!("error: {why}\n")
            };
            return (report, true);
        }
    };
    let report = native.report();
    let compiled = report.iter().filter(|f| f.native).count();
    if json {
        let built = serde_json::json!({
            "schema": "wyrd.build.v0",
            "file": path,
            "target": "native (Cranelift)",
            "compiled": compiled,
            "functions": report,
        });
        return (built.to_string(), false);
    }
    let mut out = String::new();
    for function in report {
        match &function.why_not {
            None if function.asks > 0 => {
                let _ = writeln!(
                    out,
                    "native       {} (asks the run for {})",
                    function.name,
                    count(function.asks, "expression")
                );
            }
            None => {
                let _ = writeln!(out, "native       {}", function.name);
            }
            Some(why) => {
                let _ = writeln!(out, "interpreter  {}: {why}", function.name);
            }
        }
    }
    let _ = writeln!(
        out,
        "{compiled} of {} compiled to native code (Cranelift); the others are left to the \
         interpreter",
        count(report.len(), "function")
    );
    (out, false)
}

/// `wyrd run --native`: checked as any run is, then its entry point run as compiled
/// code, or refused with the reason it did not compile and the interpreter as the
/// repair (`W4001`).
fn native_command(args: &RunArgs, json: bool) -> Result<(String, i32)> {
    let file = args.file.as_deref().context("a program to run")?;
    let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
    let (checked, failed) = check_report(file, &source, json);
    if failed {
        return Ok((checked, 1));
    }
    let parsed = parse(&source);
    let mut options = RunOptions::new(&args.entry);
    options.max_steps = args.max_steps;
    if let Some(why) = carries_labels(&parsed.module, &options.grants) {
        return Ok((
            labels_not_compiled(file, &options, "--native", why, json),
            1,
        ));
    }
    let native = wyrd_native::compile(&parsed.module).map_err(anyhow::Error::msg)?;
    let functions = native.report().len();
    let compiled = native.report().iter().filter(|f| f.native).count();
    if let Some(why) = native.why_not(&args.entry) {
        let repair = "run it on the interpreter: leave out `--native`";
        if json {
            let mut facts = run_facts(file, &options, "refused");
            facts.insert(
                "refusals".into(),
                serde_json::json!([{
                    "code": codes::NOT_COMPILED,
                    "message": why,
                    "repair": { "description": repair, "flag": "--native" },
                }]),
            );
            facts.insert(
                "native".into(),
                serde_json::json!({ "compiled": compiled, "functions": functions }),
            );
            return Ok((serde_json::Value::Object(facts).to_string(), 1));
        }
        return Ok((
            format!(
                "not run natively:\nerror[{}]: {why}\n  repair: {repair}\n",
                codes::NOT_COMPILED
            ),
            1,
        ));
    }
    let limits = wyrd_native::Limits {
        steps: args.max_steps,
        ..wyrd_native::Limits::default()
    };
    match native.run(&args.entry, limits) {
        Ok(run) => {
            if json {
                let mut facts = run_facts(file, &options, "ok");
                facts.insert("value".into(), serde_json::json!(run.value));
                facts.insert(
                    "native".into(),
                    serde_json::json!({
                        "compiled": compiled,
                        "functions": functions,
                        "steps": run.steps,
                    }),
                );
                return Ok((serde_json::Value::Object(facts).to_string(), 0));
            }
            Ok((
                format!(
                    "{} -> {}  (native: {compiled} of {} compiled, {})\n",
                    args.entry,
                    run.value,
                    count(functions, "function"),
                    count(usize::try_from(run.steps).unwrap_or(usize::MAX), "step")
                ),
                0,
            ))
        }
        // Compiled code that holds values leaves a failure to the interpreter, which
        // reports it in full: run the entry point there, with its core still compiled.
        Err(err)
            if err.error == wyrd_eval::EvalError::Other(wyrd_native::INTERPRETED.to_string()) =>
        {
            let config = wyrd_eval::RunConfig {
                step_limit: args.max_steps,
                compile: Some(wyrd_native::tiered),
                ..wyrd_eval::RunConfig::default()
            };
            match wyrd_eval::run_module(&parsed.module, &args.entry, config) {
                Ok(run) => Ok((format!("{} -> {}\n", args.entry, run.value), 0)),
                Err(err) => Ok((runtime_error_report(file, &source, &options, &err, json), 1)),
            }
        }
        Err(err) => Ok((runtime_error_report(file, &source, &options, &err, json), 1)),
    }
}

/// The report of a run that started: what it printed, and how it ended.
fn outcome_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    outcome: &Result<wyrd_eval::Run, wyrd_eval::RuntimeError>,
    json: bool,
) -> (String, bool) {
    report_of(
        path,
        source,
        options,
        &wyrd_eval::Outcome::of(outcome),
        json,
    )
}

/// The report of a run's outcome, written from the outcome as data, so that a run made
/// inside a component reads exactly as one made here (M23).
pub(crate) fn report_of(
    path: &str,
    source: &str,
    options: &RunOptions,
    outcome: &wyrd_eval::Outcome,
    json: bool,
) -> (String, bool) {
    let entry = options.entry;
    match outcome {
        wyrd_eval::Outcome::Finished(run) => {
            if json {
                let mut facts = run_facts(path, options, "ok");
                facts.insert("value".into(), run.value.clone());
                facts.insert("output".into(), serde_json::json!(run.output));
                facts.insert("performances".into(), run.performances.into());
                if let Some(compiled) = facts.get_mut("compiled") {
                    compiled["calls"] = run.native.calls.into();
                    compiled["called_back"] = run.native.called_back.into();
                    compiled["handed_back"] = run.native.handed_back.into();
                }
                // A run that spawned actors says what they did (M24).
                if run.actors.any() {
                    facts.insert(
                        "actors".into(),
                        serde_json::to_value(run.actors).unwrap_or_default(),
                    );
                }
                return (serde_json::Value::Object(facts).to_string(), false);
            }
            let mut out = String::new();
            for line in &run.output {
                let _ = writeln!(out, "{line}");
            }
            // Who it ran as is said when it was someone other than the operator.
            let acting = if options.principal == wyrd_eval::operator() {
                String::new()
            } else {
                format!(", as {}", options.principal)
            };
            // A run with its core compiled says how much of it was.
            let compiled = options
                .compiled
                .map_or_else(String::new, |(native, functions)| {
                    let number = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
                    let asked = match run.native.called_back {
                        0 => String::new(),
                        n => format!(", {} back", count(number(n), "call")),
                    };
                    let back = match run.native.handed_back {
                        0 => String::new(),
                        n => format!(", {n} handed back"),
                    };
                    format!(
                        ", compiled: {native} of {}, {}{asked}{back}",
                        count(functions, "function"),
                        count(number(run.native.calls), "native call")
                    )
                });
            let _ = writeln!(
                out,
                "\n{entry} -> {}  ({}, seed {}{acting}{compiled})",
                run.shown,
                count(
                    usize::try_from(run.performances).unwrap_or(usize::MAX),
                    "effect performance"
                ),
                options.seed,
            );
            if run.actors.any() {
                let _ = writeln!(out, "{}", actors_line(&run.actors));
            }
            (out, false)
        }
        wyrd_eval::Outcome::Failed(failure) => {
            (failure_report(path, source, options, failure, json), true)
        }
    }
}

/// What a run's actors did, in a line: `actors: 2 spawned, 5 messages delivered,
/// 1 failed, 1 restarted`. What none of them did goes unsaid.
fn actors_line(actors: &wyrd_eval::ActorStats) -> String {
    let number = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let mut line = format!(
        "actors: {} spawned, {} delivered",
        actors.spawned,
        count(number(actors.delivered), "message")
    );
    for (n, what) in [
        (actors.failed, "failed"),
        (actors.restarted, "restarted"),
        (actors.stopped, "stopped"),
        (actors.escalated, "escalated"),
        (actors.undelivered, "undelivered"),
    ] {
        if n > 0 {
            let _ = write!(line, ", {n} {what}");
        }
    }
    line
}

/// The grants a program's own text points at: the hosts and paths it names, as
/// literals, in the operations that reach them. A hint for the operator and no more —
/// the program does not get to say what it is allowed.
pub(crate) fn suggested_grants(module: &Module) -> Vec<String> {
    fn visit(expr: &Expr, found: &mut BTreeSet<String>) {
        if let Expr::Call { callee, args, .. } = expr {
            if let (Expr::Field { field, .. }, Some(target)) = (callee.as_ref(), args.first()) {
                // A target built with `++` begins with its literal part.
                if let Expr::Lit {
                    value: Lit::Str { value },
                    ..
                } = target.value.leftmost()
                {
                    match field.text.as_str() {
                        "get" | "post" => {
                            if let Ok(url) = wyrd_eval::url::Url::parse(value) {
                                found.insert(format!("--grant net={}", url.authority()));
                            }
                        }
                        "read" | "list" | "exists" => {
                            found.insert(format!("--grant fs.read={value}"));
                        }
                        "write" => {
                            found.insert(format!("--grant fs.write={value}"));
                        }
                        _ => {}
                    }
                }
            }
        }
        // `model.narrow(models: ["provider/id"])` names the models it means to call.
        if let Expr::Call { callee, args, .. } = expr {
            if let (Expr::Field { field, .. }, Some(models)) = (callee.as_ref(), args.first()) {
                let named = models.name.as_ref().is_some_and(|n| n.text == "models");
                if let (true, "narrow", Expr::List { elems, .. }) =
                    (named, field.text.as_str(), &models.value)
                {
                    for item in elems {
                        if let Expr::Lit {
                            value: Lit::Str { value },
                            ..
                        } = item
                        {
                            found.insert(format!("--grant model={value}"));
                        }
                    }
                }
            }
        }
        expr.for_each_child(&mut |child| visit(child, found));
    }

    let mut found = BTreeSet::new();
    for item in &module.items {
        if let Item::Fn {
            body: FnBody::Block { block },
            ..
        } = item
        {
            block.for_each_expr(&mut |expr| visit(expr, &mut found));
        }
    }
    found.into_iter().collect()
}

/// The report for a run refused before it started: its entry point asks for a
/// capability that no grant supplies (§9.4).
fn refusal_report(
    path: &str,
    source: &str,
    module: &Module,
    options: &RunOptions,
    missing: &[Ungranted],
    json: bool,
) -> String {
    let suggested = suggested_grants(module);
    let message = |m: &Ungranted| {
        format!(
            "`{}` takes `{}: {}`, and this run was not granted `{}`",
            options.entry, m.parameter, m.capability, m.capability
        )
    };
    // The grants the program's text points at, for the kind that is missing.
    let named = |m: &Ungranted| -> Vec<&String> {
        let prefix = format!("--grant {}", m.grant);
        suggested
            .iter()
            .filter(|flag| flag.starts_with(&prefix))
            .collect()
    };
    if json {
        let refusals: Vec<_> = missing
            .iter()
            .map(|m| {
                let at = m.span.locate(source);
                serde_json::json!({
                    "code": codes::UNGRANTED_CAPABILITY,
                    "message": message(m),
                    "parameter": m.parameter,
                    "capability": m.capability,
                    "line": at.line,
                    "column": at.col,
                    "repair": {
                        "description": "grant it when running; what to grant is the operator's decision",
                        "flag": m.flag(),
                        "suggestions": named(m),
                    },
                })
            })
            .collect();
        let mut facts = run_facts(path, options, "refused");
        facts.insert("refusals".into(), refusals.into());
        return serde_json::Value::Object(facts).to_string();
    }
    let mut out =
        String::from("not run — the entry point asks for authority this run was not granted:\n");
    for m in missing {
        let at = m.span.locate(source);
        let _ = writeln!(
            out,
            "error[{}]: {}\n  --> {}:{}\n  repair: grant it when running: `{}`",
            codes::UNGRANTED_CAPABILITY,
            message(m),
            at.line,
            at.col,
            m.flag()
        );
        for flag in named(m) {
            let _ = writeln!(out, "          the program names: `{flag}`");
        }
    }
    out.push_str(
        "nothing is granted by default: what a run may touch is the operator's decision\n",
    );
    out
}

/// What a flow refusal's repair says (M31): where data may go is the operator's call, as
/// what a run may touch is.
const FLOW_REPAIR: &str = "if this data may go there, clear it";

/// Whether a module declares a labeled field (M31): its values carry labels, which
/// compiled code does not.
fn declares_labels(module: &Module) -> bool {
    module.items.iter().any(|item| {
        matches!(item, Item::Struct { fields, .. }
            if fields.iter().any(|field| !field.labels.is_empty()))
    })
}

/// Why a run's values carry labels whatever its `--label` flags say (M31, M32), if they
/// do: the module declares a labeled field, or the run is granted a `Declassify`, whose
/// result carries the labels it is told to keep. Compiled code carries none.
fn carries_labels(module: &Module, grants: &Grants) -> Option<&'static str> {
    if declares_labels(module) {
        Some(
            "the module declares labels, which compiled code does not carry: a run with \
             labels is interpreted",
        )
    } else if grants.declassify.is_empty() {
        None
    } else {
        Some(
            "the run is granted a `Declassify`, and what one gives back carries labels, which \
             compiled code does not carry: a run with labels is interpreted",
        )
    }
}

/// The refusal of compiled code for a run whose values carry labels (M31).
fn labels_not_compiled(
    file: &str,
    options: &RunOptions,
    flag: &str,
    why: &str,
    json: bool,
) -> String {
    let repair = format!("run it on the interpreter: leave out `{flag}`");
    if json {
        let mut facts = run_facts(file, options, "refused");
        facts.insert(
            "refusals".into(),
            serde_json::json!([{
                "code": codes::NOT_COMPILED,
                "message": why,
                "repair": { "description": repair, "flag": flag },
            }]),
        );
        return serde_json::Value::Object(facts).to_string();
    }
    format!(
        "not run compiled:\nerror[{}]: {why}\n  repair: {repair}\n",
        codes::NOT_COMPILED
    )
}

/// The report for a run that failed at runtime.
fn runtime_error_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    err: &wyrd_eval::RuntimeError,
    json: bool,
) -> String {
    failure_report(path, source, options, &wyrd_eval::Failure::of(err), json)
}

/// The report for a run that failed at runtime, written from the failure as data.
fn failure_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    err: &wyrd_eval::Failure,
    json: bool,
) -> String {
    let at = err.span.locate(source);
    // A grant that narrows nothing stops the run before it starts: a refusal, like an
    // entry point asking for what was not granted.
    if let Some(narrows) = &err.narrows_nothing {
        return narrows_nothing_report(path, options, err, narrows.fix.as_deref(), at, json);
    }
    // A denial by the operator's own grant names the grant that would permit it.
    // Whether to give it is their decision, so it is offered, not assumed.
    let grant = err.grant.as_deref();
    if json {
        let mut facts = run_facts(path, options, "error");
        facts.insert("error".into(), err.message.clone().into());
        facts.insert("code".into(), err.code.clone().into());
        facts.insert("output".into(), serde_json::json!(err.output));
        facts.insert("line".into(), at.line.into());
        facts.insert("column".into(), at.col.into());
        // The limit that refused, as data: which capability, what kind of limit, who
        // set it, what it allows, and what was asked.
        if let Some(limit) = &err.limit {
            facts.insert("limit".into(), limit.clone());
        }
        let edit = err.repair.as_ref().map(|repair| {
            let from = repair.span.locate(source);
            let to = Span::new(repair.span.end as usize, repair.span.end as usize).locate(source);
            serde_json::json!({
                "description": repair.description,
                "replacement": repair.replacement,
                "span": repair.span,
                "line": from.line,
                "column": from.col,
                "end_line": to.line,
                "end_column": to.col,
            })
        });
        if let Some(denied) = &err.denied {
            // A flow a policy's rule denies (M34): what was being sent where, and the rule.
            // No flag lets it go, so its one repair, where there is one, is the edit that
            // declassifies at the sink.
            facts.insert("denied".into(), serde_json::json!(denied));
        }
        if let Some(flow) = &err.flow {
            // A refused flow's first repair is the operator's flag. Its second, where the
            // code at the sink holds a `Declassify` that covers it, is the edit that
            // declassifies there (M32).
            facts.insert("flow".into(), serde_json::json!(flow));
            facts.insert(
                "repair".into(),
                serde_json::json!({
                    "description": FLOW_REPAIR,
                    "flag": flow.clear,
                }),
            );
            if let Some(edit) = edit {
                facts.insert("declassify".into(), edit);
            }
        } else if let Some(edit) = edit {
            facts.insert("repair".into(), edit);
        } else if let Some(flag) = grant {
            facts.insert(
                "repair".into(),
                serde_json::json!({
                    "description": "if the program should be allowed this, grant it",
                    "flag": flag,
                }),
            );
        }
        return serde_json::Value::Object(facts).to_string();
    }
    // Show what the program managed to emit before it failed: it really did print
    // those lines, and discarding them would misreport the run.
    let mut out = String::new();
    for line in &err.output {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(
        out,
        "\nruntime error[{}]: {}\n  --> {}:{}",
        err.code, err.message, at.line, at.col
    );
    if let Some(flow) = &err.flow {
        let _ = writeln!(out, "  repair: {FLOW_REPAIR}: `{}`", flow.clear);
        if let Some(repair) = &err.repair {
            let _ = writeln!(out, "  or: {}", repair.description);
        }
    } else if let Some(repair) = &err.repair {
        let _ = writeln!(out, "  repair: {}", repair.description);
    } else if let Some(flag) = grant {
        let _ = writeln!(
            out,
            "  repair: if the program should be allowed this, grant it: `{flag}`"
        );
    }
    if err.step_limit {
        let _ = writeln!(
            out,
            "  hint: a long run needs a larger budget (`--max-steps {}`); a loop that \
             never ends needs a fix",
            options.max_steps.saturating_mul(10)
        );
    }
    out
}

/// The report for a run refused before it started because a grant narrows something
/// that is not there: a limit the operator asked for that nothing would be held to.
fn narrows_nothing_report(
    path: &str,
    options: &RunOptions,
    err: &wyrd_eval::Failure,
    fix: Option<&str>,
    at: wyrd_syntax::LineCol,
    json: bool,
) -> String {
    let repair = match fix {
        Some(flag) => format!("write it as `{flag}`"),
        None => {
            "leave the flag out, or name a capability and a parameter the program has".to_string()
        }
    };
    if json {
        let mut facts = run_facts(path, options, "refused");
        facts.insert(
            "refusals".into(),
            serde_json::json!([{
                "code": err.code,
                "message": err.message,
                "line": at.line,
                "column": at.col,
                "repair": { "description": repair, "flag": fix },
            }]),
        );
        return serde_json::Value::Object(facts).to_string();
    }
    format!(
        "not run — a grant narrows something this program does not have:\nerror[{}]: {}\n  \
         --> {}:{}\n  repair: {repair}\n",
        err.code, err.message, at.line, at.col
    )
}

/// A one-line outline of a top-level item, for the `parse` command's readable view.
fn outline_item(item: &Item) -> String {
    match item {
        Item::Use { path, group, .. } => {
            if group.is_empty() {
                format!("use {}", path.dotted())
            } else {
                let names: Vec<_> = group.iter().map(|g| g.text.as_str()).collect();
                format!("use {} {{{}}}", path.dotted(), names.join(", "))
            }
        }
        Item::Struct { name, fields, .. } => {
            format!("struct {} ({})", name.text, count(fields.len(), "field"))
        }
        Item::Enum { name, variants, .. } => {
            format!("enum {} ({})", name.text, count(variants.len(), "variant"))
        }
        Item::Trait { name, methods, .. } => {
            format!("trait {} ({})", name.text, count(methods.len(), "method"))
        }
        Item::Capability {
            name, operations, ..
        } => format!(
            "capability {} ({})",
            name.text,
            count(operations.len(), "operation")
        ),
        Item::Fn { sig, body, .. } => {
            let mut line = format!("fn {}({})", sig.name.text, count(sig.params.len(), "param"));
            if let Some(ret) = &sig.ret {
                let _ = write!(line, " -> {}", type_head(ret));
            }
            if !sig.uses.is_empty() {
                let effects: Vec<_> = sig
                    .uses
                    .iter()
                    .map(wyrd_syntax::ast::Path::dotted)
                    .collect();
                let _ = write!(line, " uses {{{}}}", effects.join(", "));
            }
            if !sig.requires.is_empty() {
                let _ = write!(line, " requires {}", sig.requires.len());
            }
            match body {
                FnBody::Hole { .. } => line.push_str(" = ???"),
                FnBody::Signature => line.push_str(" (signature)"),
                FnBody::Block { .. } => {}
            }
            line
        }
    }
}

/// A short rendering of a type's head, for outlines.
fn type_head(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.dotted(),
        Type::Ref { mutable, inner, .. } => {
            let amp = if *mutable { "&mut " } else { "&" };
            format!("{amp}{}", type_head(inner))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_json_has_a_schema() {
        let v: serde_json::Value = serde_json::from_str(&version_report(true)).unwrap();
        assert_eq!(v["schema"], "wyrd.version.v0");
        assert_eq!(v["version"], VERSION);
    }

    #[test]
    fn hash_report_is_stable_and_matches_store() {
        let bytes = b"module forecast.core";
        let expected = ContentHash::of(bytes).to_hex();
        let v: serde_json::Value =
            serde_json::from_str(&hash_report("forecast.wy", bytes, true)).unwrap();
        assert_eq!(v["hash"], expected);
        assert_eq!(v["algorithm"], "blake3");
    }

    #[test]
    fn tokens_report_flags_errors() {
        let (_report, had_errors) = tokens_report("x.wy", "let x = `", false);
        assert!(had_errors, "unexpected char should set the error flag");

        let (_report, clean) = tokens_report("x.wy", "let x = 1", false);
        assert!(!clean, "valid input should not flag errors");
    }

    #[test]
    fn tokens_json_lists_labels() {
        let (report, _) = tokens_report("x.wy", "fn main", true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["tokens"][0]["label"], "fn");
        assert_eq!(v["tokens"][1]["text"], "main");
    }

    #[test]
    fn parse_json_has_module_and_schema() {
        let (report, had_errors) = parse_report("x.wy", "module a.b\nfn f() { x }", true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.parse.v0");
        assert_eq!(v["module"]["name"]["segments"][1]["text"], "b");
        assert_eq!(v["module"]["items"][0]["kind"], "fn");
    }

    #[test]
    fn parse_report_flags_missing_brace_with_a_code() {
        let (report, had_errors) = parse_report("x.wy", "module m\nstruct S { a: T ", false);
        assert!(had_errors);
        assert!(
            report.contains("W0100"),
            "should render the expected-token code"
        );
    }

    #[test]
    fn parse_outline_names_the_items() {
        let (report, _) = parse_report("x.wy", "module m\nstruct Site { a: T }", false);
        assert!(report.contains("module m"));
        assert!(report.contains("struct Site (1 field)"));
    }

    #[test]
    fn holes_json_lists_obligations() {
        let src = "module m
fn f(a: T) -> R uses { io.net } requires a.ok() = ???
fn g() { 1 }";
        let (report, _) = holes_report("x.wy", src, true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.holes.v0");
        let holes = v["holes"].as_array().unwrap();
        assert_eq!(holes.len(), 1, "only `f` is a hole; `g` has a body");
        assert_eq!(holes[0]["name"], "f");
        assert_eq!(holes[0]["effects"][0], "io.net");
        assert_eq!(holes[0]["requires"], 1);
        assert!(holes[0]["signature"]
            .as_str()
            .unwrap()
            .contains("fn f(a: T) -> R"));
    }

    #[test]
    fn holes_reports_none_for_a_fully_implemented_module() {
        let (report, _) = holes_report(
            "x.wy",
            "module m
fn f() { 1 }",
            true,
        );
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["holes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn bench_json_reports_coverage_above_the_floor() {
        let (report, code) = bench_report(true);
        assert_eq!(code, 0, "the gate should pass");
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.bench.v0");
        let coverage = v["repair_coverage"].as_f64().unwrap();
        let floor = v["repair_coverage_floor"].as_f64().unwrap();
        assert!(coverage >= floor, "coverage {coverage} below floor {floor}");
        // The artifact must disclaim the metric it does not produce.
        assert!(v["does_not_measure"].as_str().unwrap().contains("G1"));
    }

    #[test]
    fn fmt_is_idempotent() {
        let src = "module m\nfn   f ( )  {  g( 1 )  }";
        let (once, _) = fmt_report("x.wy", src, false);
        let (twice, _) = fmt_report("x.wy", &once, false);
        assert_eq!(once, twice, "fmt(fmt(x)) == fmt(x)");
    }

    #[test]
    fn fmt_refuses_to_format_broken_input() {
        let (report, had_errors) = fmt_report("x.wy", "module m\nstruct S { a: T ", true);
        assert!(had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert!(v["formatted"].is_null(), "must not emit lossy output");
    }

    #[test]
    fn defs_lists_definitions_but_not_uses() {
        let src = "module m\nuse std.io\nstruct S { a: T }\nfn f() { x }";
        let (report, had_errors) = defs_report("x.wy", src, true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.defs.v0");
        let defs = v["definitions"].as_array().unwrap();
        assert_eq!(defs.len(), 2, "the `use` is not a definition");
        assert_eq!(defs[0]["kind"], "struct");
        assert_eq!(v["store"]["objects"], 2);
    }

    #[test]
    fn effects_json_reports_rows_and_source() {
        let src = "module m\nfn draw() uses { random } = ???\nfn caller() { draw() }";
        let (report, had_errors) = effects_report("x.wy", src, true);
        assert!(!had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["schema"], "wyrd.effects.v0");
        let fns = v["functions"].as_array().unwrap();
        assert_eq!(fns[0]["name"], "draw");
        assert_eq!(fns[0]["source"], "declared");
        assert_eq!(fns[1]["name"], "caller");
        assert_eq!(fns[1]["source"], "inferred");
        assert_eq!(
            fns[1]["effects"][0], "random",
            "effects propagate to callers"
        );
    }

    #[test]
    fn effects_report_flags_a_row_violation_with_a_repair() {
        let src = "module m\nfn draw() uses { random } = ???\nfn f() uses {} { draw() }";
        let (report, had_errors) = effects_report("x.wy", src, true);
        assert!(had_errors);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        let diag = &v["diagnostics"][0];
        assert_eq!(diag["code"], "W0201");
        assert_eq!(diag["repair"]["replacement"], "uses { random }");
    }

    #[test]
    fn effects_refuses_to_check_broken_input() {
        let (report, had_errors) = effects_report("x.wy", "module m\nfn f( {", false);
        assert!(had_errors);
        assert!(report.contains("not checked"), "got: {report}");
    }

    #[test]
    fn defs_dedup_identical_definitions_in_the_store() {
        // Two definitions with the same erased canonical form share one store object,
        // even though both are listed. (M2 keeps the definition's own name, so this
        // needs matching names and bodies — a local rename would also dedup.)
        let src = "module m\nfn a() { g(1) }\nfn a() { g( 1 ) }";
        let (report, _) = defs_report("x.wy", src, true);
        let v: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(v["definitions"].as_array().unwrap().len(), 2);
        assert_eq!(v["store"]["objects"], 1, "identical content addresses once");
    }
}

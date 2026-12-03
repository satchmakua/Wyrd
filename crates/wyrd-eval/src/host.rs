//! The host: everything outside the program that a run can reach.
//!
//! The interpreter has no way to touch the world itself. Reading a file, making a
//! request, looking up an environment variable, reading the real clock: each is a call
//! on a [`Host`] the embedder supplies, made only after the broker has authorized it.
//! That keeps authority out of this crate (§9.4: no ambient authority in library code)
//! and puts every external interaction of a run behind one interface, which is the
//! interface a journal records and a replay answers (§13.2).
//!
//! [`NoWorld`] is the host a run gets unless it is given another: a program can
//! compute, print, and draw seeded random numbers, and can reach nothing.

use std::path::{Component, Path, PathBuf};

/// Where `path` points as written, relative to `cwd` if it is not absolute: `.` and `..`
/// are removed from the text, and the filesystem is not consulted.
///
/// Every host locates paths this way, so a replay locates them exactly as the run it
/// replays did, given the same `cwd`.
#[must_use]
pub fn locate(cwd: &Path, path: &str) -> PathBuf {
    let mut place = PathBuf::new();
    for component in cwd.join(path).components() {
        match component {
            Component::CurDir => {}
            // At the root there is nothing above to go to, and `pop` leaves it there.
            Component::ParentDir => {
                place.pop();
            }
            other => place.push(other),
        }
    }
    place
}

/// What the interpreter knows about the interactions it is about to have the host
/// perform, that the host's own arguments do not say: the operation the program asked
/// for, what it named, and the authority it used (§13.4). A host that keeps no record
/// ignores it; a journal records it as the provenance of each interaction.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Provenance {
    /// What is being done: a capability operation (`Fs.read`, `Net.get`), an ambient
    /// one (`env.get`, `clock.now`), or `grant` while the runtime resolves where a
    /// granted directory really is.
    pub operation: String,
    /// What the program named: a path or URL as written, a variable's name, a grant.
    pub target: String,
    /// The capability's derivation, from the operator's grant down: each step as the
    /// broker describes it (see [`crate::Broker::lineage`]). Empty for an ambient
    /// operation, which no capability governs.
    pub authority: Vec<String>,
    /// Who it is done as: the acting principal's chain, root first (§9.5). Empty in a
    /// record made before principals were recorded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub principal: String,
    /// The actor whose behavior is doing it, by name (§13.6, M24): empty for the run's
    /// own code, and in a record made before actors.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actor: String,
    /// The calls that led here, outermost first: the entry point, then each function
    /// called on the way to this operation, a function literal named for the
    /// definition it is written in (§13.4). Empty for a process, and in a record made
    /// before calls were recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    /// The definitions that ran since the operation before this one, in name order:
    /// so the definitions that ran before an interaction are those named here and in
    /// every interaction before it. On the `end` the interpreter tells last, the ones
    /// that ran after the last operation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ran: Vec<String>,
    /// The labels on what the operation sent out of the run (§13.4, M31). Empty when it
    /// sent nothing labeled, and in a record made before labels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels_in: Vec<String>,
    /// The labels its answer was given: those of what it was sent, and those the
    /// operator put on where it answered from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels_out: Vec<String>,
}

/// One HTTP request, to be made as written: no redirects followed, nothing added but
/// what the transport needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    /// `GET`, `POST`, `PUT`, `PATCH`, or `DELETE`.
    pub method: &'static str,
    /// An absolute URL, already parsed and rebuilt (see [`crate::url`]).
    pub url: String,
    /// Header names and values, in order.
    pub headers: Vec<(String, String)>,
    /// The request's body, if it has one.
    pub body: Option<String>,
}

/// One HTTP response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// Header names, lower-case, and values, in order.
    pub headers: Vec<(String, String)>,
    /// The response's body.
    pub body: String,
}

impl HttpResponse {
    /// The first value of a header, by its lower-case name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the operator says a model costs: nanodollars for each input token and for each
/// output token. A dollar per million tokens is a thousand of these a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Price {
    /// Nanodollars for each input token.
    pub input: u64,
    /// Nanodollars for each output token.
    pub output: u64,
}

impl Price {
    /// What `input` and `output` tokens cost, in nanodollars.
    #[must_use]
    pub fn of(self, input: u64, output: u64) -> u64 {
        input
            .saturating_mul(self.input)
            .saturating_add(output.saturating_mul(self.output))
    }
}

/// Nanodollars as dollars, to the millionth: `$0.003140`.
#[must_use]
pub fn dollars(nanodollars: u64) -> String {
    let micro = nanodollars / 1_000;
    format!("${}.{:06}", micro / 1_000_000, micro % 1_000_000)
}

/// One call to a model: text in, text out. It carries no tools, so what comes back is
/// data and never authority (§14.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCall {
    /// The provider the model is granted under, which says how it is spoken to:
    /// `anthropic`.
    pub provider: String,
    /// The model's id with that provider: `claude-opus-5-5`.
    pub model: String,
    /// Where that provider's calls go. The operator decides this, never the program.
    pub endpoint: String,
    /// What the model is told before the prompt, if anything.
    pub system: Option<String>,
    /// The prompt.
    pub prompt: String,
    /// The most output tokens the answer may take.
    pub max_tokens: u64,
    /// What the operator said the model costs, so a record of the call can say what
    /// it cost.
    pub price: Option<Price>,
}

/// A model's answer, and what the service says the call used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelAnswer {
    /// The answer's text.
    pub text: String,
    /// Input tokens, as the service counted them.
    pub input_tokens: u64,
    /// Output tokens, as the service counted them.
    pub output_tokens: u64,
    /// Why the answer ended: `end`, `max_tokens`, `refusal`, or the service's own word
    /// for anything else.
    pub stop: String,
}

/// A file cited as evidence (M31.6, ADR-0038): something another tool made, such as a
/// Kinescope bundle or a gatecheck report, which a run says it had, by hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Citation {
    /// The path as the process wrote it: what `wyrd journal verify --evidence` looks
    /// for again, under the directory it is given.
    pub path: String,
    /// Where the file really is, once the broker has admitted it as a read.
    pub real: PathBuf,
    /// What kind of evidence it is: a name such as `kinescope.bundle`.
    pub kind: String,
}

/// What a cited file held when it was cited: its size and two hashes of its bytes,
/// never the bytes. SHA-256 is there beside BLAKE3 so that a tool with only a standard
/// library can check a citation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// How many bytes the file held.
    pub size: u64,
    /// The BLAKE3 hash of its bytes, in lower-case hexadecimal.
    pub blake3: String,
    /// The SHA-256 hash of its bytes, in lower-case hexadecimal.
    pub sha256: String,
}

/// One declassification (§11.3, M32, ADR-0041): labels taken off a value by a
/// `Declassify` that covers them, for a reason the program states. It reaches nothing
/// outside the run. A record holds it all the same: which data stopped being held, by
/// what authority, and why, is what an auditor asks of a run that sent it somewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declassification {
    /// The labels taken off, in name order: each one the value carried, on it or inside
    /// it, that the result does not keep.
    pub removed: Vec<String>,
    /// The labels the result carries, in name order.
    pub to: Vec<String>,
    /// The reason the program gave. It carries no label, so it is written in the clear.
    pub reason: String,
    /// What was declassified: the value as `wyrd run --json` writes one, with the
    /// labels it carried beside each part that carried them.
    pub value: String,
}

/// The world outside a run.
///
/// Every method is one external interaction. Failures the program can handle come back
/// as `Err(message)`, with a message that does not depend on the platform, so a
/// program behaves the same wherever it runs.
///
/// A host does not decide what is permitted. The filesystem methods take the *real*
/// location [`Host::fs_resolve`] returned, and the interpreter calls them only once
/// the broker has authorized that location.
pub trait Host {
    /// Where a path points *as written*: absolute, with `.` and `..` removed from the
    /// text. This does not look at the filesystem, and must not: it is what the broker
    /// checks before the filesystem is consulted at all. Asking where a path really
    /// leads is itself an act — a path on a network share makes the machine contact
    /// that server just to ask whether the file exists — so a path that is outside
    /// every granted directory even as written is refused without the question being
    /// asked.
    fn fs_locate(&mut self, path: &str) -> PathBuf;

    /// The real location a path names: absolute, with every symbolic link and `..`
    /// resolved, so that "is this beneath that directory?" can be answered by
    /// comparing paths. A path that does not exist yet resolves to where it would be
    /// created. This reads no file contents and reports nothing to the program.
    ///
    /// # Errors
    ///
    /// Returns why the path has no single real location: a symbolic link that leads
    /// nowhere, or a `..` through something that does not exist.
    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String>;

    /// The text of a file.
    ///
    /// # Errors
    ///
    /// Returns a message if there is no such file, it is not UTF-8 text, or it cannot
    /// be read.
    fn fs_read(&mut self, real: &Path) -> Result<String, String>;

    /// Write a file, replacing it if it exists and creating missing directories.
    ///
    /// # Errors
    ///
    /// Returns a message if the file cannot be written.
    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String>;

    /// The names in a directory, sorted, each directory's name ending in `/`.
    ///
    /// # Errors
    ///
    /// Returns a message if there is no such directory or it cannot be read.
    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String>;

    /// Whether a file or directory is there.
    fn fs_exists(&mut self, real: &Path) -> bool;

    /// Make one HTTP request and return its response, whatever its status.
    ///
    /// # Errors
    ///
    /// Returns a message if no response arrived: the host was not found, the
    /// connection failed, the request timed out.
    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String>;

    /// Ask a model one thing and return its answer, with what the call used. There
    /// is no default: every host decides what a model is — a service, a record, or
    /// nothing at all.
    ///
    /// # Errors
    ///
    /// Returns a message if no answer arrived: the endpoint was not reached, the
    /// service refused the request or was busy, or the answer could not be read.
    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String>;

    /// The real value of an environment variable, if it is set.
    fn env(&mut self, name: &str) -> Option<String>;

    /// The real time, in milliseconds since the Unix epoch.
    fn now_ms(&mut self) -> i64;

    /// Wait `ms` milliseconds of real time. A host with no real clock returns at once.
    fn sleep_ms(&mut self, ms: u64);

    /// Run one of an embedding process's own tools — code the broker cannot see
    /// into — named `name` and given `args`, and give back what it answered. A live
    /// host runs it; a recording host writes the call and its answer down; a
    /// replaying host answers from the record and runs nothing (§15.4). A Wyrd run
    /// never calls this: it is how a session embedding Weft journals a process's
    /// calls.
    ///
    /// # Errors
    ///
    /// Returns the tool's own failure, or why a replay could not answer it.
    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String>;

    /// Cite a file as evidence: read it, and give back its size and hashes, never its
    /// bytes (M31.6). The broker has admitted `citation.real` as a read. A live host
    /// hashes the file; a recording host writes the citation down; a replaying host
    /// answers from the record and reads nothing. There is no default: every host
    /// decides what a citation is. A Wyrd run never calls this: a session does, for a
    /// process citing what another tool made.
    ///
    /// # Errors
    ///
    /// Returns a message if there is no such file, it is a directory, or it cannot be
    /// read.
    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String>;

    /// Take note of a declassification the run has made (M32). Nothing in the world
    /// changes, so a host that keeps no record ignores it. A recording host writes it
    /// down, and a replaying host holds the run to the one it recorded: a host that
    /// wraps either has to pass it on.
    fn declassify(&mut self, _act: &Declassification) {}

    /// The provenance of the interactions that follow, until the next call to this. A
    /// host that keeps no record ignores it.
    fn provenance(&mut self, _provenance: &Provenance) {}

    /// Whether the run has to stop, and why: a replay that has diverged from its
    /// record, or a journal that can no longer be written. The interpreter asks after
    /// every interaction, and stops the run with the reason.
    fn halted(&mut self) -> Option<String> {
        None
    }
}

/// A host borrowed is a host, so one host can wrap another it does not own.
impl<H: Host + ?Sized> Host for &mut H {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        (**self).fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        (**self).fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        (**self).fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        (**self).fs_write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        (**self).fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        (**self).fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        (**self).http(request)
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        (**self).model(call)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        (**self).env(name)
    }

    fn now_ms(&mut self) -> i64 {
        (**self).now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        (**self).sleep_ms(ms);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        (**self).tool(name, args, run)
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        (**self).cite(citation)
    }

    fn declassify(&mut self, act: &Declassification) {
        (**self).declassify(act);
    }

    fn provenance(&mut self, provenance: &Provenance) {
        (**self).provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        (**self).halted()
    }
}

/// A host with no world behind it: every interaction fails. A run on it can compute
/// and print, and nothing else.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWorld;

const NO_WORLD: &str = "this run has no host to reach the world through";

impl Host for NoWorld {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        PathBuf::from(path)
    }

    fn fs_resolve(&mut self, _path: &str) -> Result<PathBuf, String> {
        Err(NO_WORLD.to_string())
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        Err(NO_WORLD.to_string())
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        Err(NO_WORLD.to_string())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        Err(NO_WORLD.to_string())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        false
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        Err(NO_WORLD.to_string())
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err(NO_WORLD.to_string())
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }

    fn now_ms(&mut self) -> i64 {
        0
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
        Err(NO_WORLD.to_string())
    }
}

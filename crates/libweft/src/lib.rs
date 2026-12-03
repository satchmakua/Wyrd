//! `libweft`: Weft embedded in a host process — direct mode (§9.6, §15.3).
//!
//! A [`Session`] gives a process what a Wyrd run is given by its operator: capabilities
//! minted from grants, a broker that holds every call to them, a host that does the
//! I/O, and — when the host records — a journal of every interaction. It holds at the
//! granularity a process allows (§15.4): each call made through the session is
//! brokered, journaled, and replayable, and the code between calls is the process's
//! own, which Weft does not see. [`CEILING`] says so row by row, and every journal a
//! session records carries it ([`process_note`]).
//!
//! A session is driven by direct calls — this crate's API, for a Rust host — or by any
//! process over JSON lines ([`protocol`]): `wyrd session` serves one, and the Python
//! SDK is its client.

pub mod protocol;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use weft_journal::{Ceiling, ProcessNote};
use wyrd_eval::broker::{Access, Limit, Root};
use wyrd_eval::url::Url;
use wyrd_eval::{
    Broker, CapId, Citation, Denial, Evidence, Grants, Host, HttpRequest, HttpResponse, NetGrant,
    Principal, Provenance,
};

/// What a session's journal vouches for, and how finely: the rows of §5.2's ladder a
/// session reaches. A Wyrd run holds each of these per effect performance; a process
/// holds them per call, because the code between its calls is its own.
pub const CEILING: &[(&str, &str)] = &[
    (
        "journal",
        "every call made through the session; what the process does any other way is not recorded",
    ),
    (
        "capabilities",
        "per process: each call through the session is brokered; the process itself is not confined",
    ),
    (
        "budgets",
        "per session: a request budget on the network the session was granted",
    ),
    (
        "replay",
        "per call: each call is answered from the record, and the code between calls runs again",
    ),
    (
        "code identity",
        "the program's main file, by hash; what it imports is not recorded",
    ),
];

/// The note a session's journal carries: which SDK recorded it, [`CEILING`], and the
/// request budget its network had, so a replay is held to the same.
#[must_use]
pub fn process_note(sdk: &str, net_requests: Option<u64>) -> ProcessNote {
    ProcessNote {
        sdk: sdk.to_string(),
        ceiling: CEILING
            .iter()
            .map(|(guarantee, granularity)| Ceiling {
                guarantee: (*guarantee).to_string(),
                granularity: (*granularity).to_string(),
            })
            .collect(),
        net_requests,
    }
}

/// The longest one wait may be: ten minutes, as for `clock.sleep`.
pub const MAX_SLEEP_MS: u64 = 600_000;

/// The longest a kind of evidence may be.
pub const MAX_KIND: usize = 64;

/// Why `kind` cannot name a kind of evidence, if it cannot (M31.6). A kind is a name of
/// letters, digits, `.`, `-`, and `_`, at most [`MAX_KIND`] characters long, such as
/// `kinescope.bundle` or `gatecheck.report`. Nothing else is held to it: what a kind
/// means is for the tools that read the citation.
#[must_use]
pub fn kind_problem(kind: &str) -> Option<String> {
    if kind.is_empty() {
        return Some(
            "a citation needs a kind, the name of what the file is, such as `kinescope.bundle`"
                .to_string(),
        );
    }
    if kind.len() > MAX_KIND {
        return Some(format!(
            "a kind is at most {MAX_KIND} characters; this one has {}",
            kind.len()
        ));
    }
    let named = kind
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    (!named)
        .then(|| format!("`{kind}` is not a kind: a kind is letters, digits, `.`, `-`, and `_`"))
}

/// What the operator grants a session.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// The authority its calls may use (§9.4).
    pub grants: Grants,
    /// The environment the process may read through the session: a value the operator
    /// gave, or `None` to pass the real one through. A variable not named here does not
    /// exist for the session (§13.8).
    pub env: BTreeMap<String, Option<String>>,
    /// Who the session acts as (§9.5).
    pub principal: Principal,
    /// The most requests the session's network may make, if it is metered.
    pub net_requests: Option<u64>,
}

/// Why a call through a session did not succeed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The broker refused it: it reaches past what the session was granted. A denial
    /// ends the session, as it ends a Wyrd run (§9.7): a process reaching past its grant
    /// is outside what it was granted for. `grant` is the flag that would allow it,
    /// where one would.
    Denied {
        /// What was refused, in words.
        message: String,
        /// The flag that would allow it, where one would.
        grant: Option<String>,
    },
    /// The world answered with a failure — no such file, a refused connection — which
    /// the process may handle. The session goes on.
    Failed(String),
    /// The session has stopped: after a denial, because a replay parted from its
    /// record, or because its journal could not be written.
    Stopped(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Denied { message, grant } => {
                write!(f, "denied: {message}")?;
                if let Some(grant) = grant {
                    write!(f, " (grant it: {grant})")?;
                }
                Ok(())
            }
            CallError::Failed(why) => f.write_str(why),
            CallError::Stopped(why) => write!(f, "the session has stopped: {why}"),
        }
    }
}

impl std::error::Error for CallError {}

/// Weft embedded in a process: grants, a broker, a host, and — if the host records — a
/// journal (§15.3).
pub struct Session<H: Host> {
    host: H,
    broker: Broker,
    fs: Option<CapId>,
    net: Option<CapId>,
    env: BTreeMap<String, Option<String>>,
    principal: Principal,
    calls: u64,
    stopped: Option<String>,
}

impl<H: Host> fmt::Debug for Session<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("principal", &self.principal.to_string())
            .field("fs", &self.fs)
            .field("net", &self.net)
            .field("calls", &self.calls)
            .field("stopped", &self.stopped)
            .finish_non_exhaustive()
    }
}

impl<H: Host> Session<H> {
    /// Start a session: mint the capabilities its grants describe. A granted directory
    /// is resolved now, through the host, so a recording holds where it really was.
    ///
    /// # Errors
    ///
    /// Returns why a granted path cannot be used, why the host stopped, or that a grant
    /// names something a session does not broker.
    pub fn new(mut host: H, config: SessionConfig) -> Result<Self, String> {
        // A session brokers files and requests. It has no model call to broker, so a
        // grant of a model would be a limit nothing holds: refused, not ignored.
        let models = &config.grants;
        if !(models.models.is_empty() && models.prices.is_empty() && models.endpoints.is_empty()) {
            return Err(
                "a session does not broker model calls: a process calls its model itself, and \
                 that call is the process's own (leave out `--grant model…`)"
                    .to_string(),
            );
        }
        // Nor has a process's data labels: there is nothing a session could declassify.
        if !config.grants.declassify.is_empty() {
            return Err(
                "a session carries no labels, so it has nothing to declassify: labels are on \
                 the values of a Wyrd program (leave out `--grant declassify=…`)"
                    .to_string(),
            );
        }
        // Nor has it a capability a program declares, to narrow by argument or meter.
        let grants = &config.grants;
        if let Some(capability) = grants.narrowed.keys().chain(grants.uses.keys()).next() {
            return Err(format!(
                "`--grant {capability}.…` narrows a capability a program declares, and a \
                 session has none"
            ));
        }
        let principal = config.principal.to_string();
        let mut broker = Broker::new();
        let fs = if config.grants.fs.is_empty() {
            None
        } else {
            let mut roots = Vec::new();
            for grant in &config.grants.fs {
                let kind = match (grant.read, grant.write) {
                    (true, true) => "fs",
                    (true, false) => "fs.read",
                    _ => "fs.write",
                };
                host.provenance(&Provenance {
                    operation: "grant".to_string(),
                    target: format!("{kind}={}", grant.path),
                    principal: principal.clone(),
                    ..Provenance::default()
                });
                let resolved = host.fs_resolve(&grant.path);
                if let Some(reason) = host.halted() {
                    return Err(reason);
                }
                let real = resolved.map_err(|why| {
                    format!("the granted path `{}` cannot be used: {why}", grant.path)
                })?;
                roots.push(Root {
                    lexical: host.fs_locate(&grant.path),
                    real,
                    written: grant.path.clone(),
                    read: grant.read,
                    write: grant.write,
                });
            }
            Some(broker.grant("Fs", Some(Limit::Roots(roots))))
        };
        let net = match &config.grants.net {
            None => None,
            Some(NetGrant::Any) => Some(broker.grant("Net", None)),
            Some(NetGrant::Hosts(hosts)) => {
                Some(broker.grant("Net", Some(Limit::Hosts(hosts.clone()))))
            }
        };
        // What the operator narrowed the network to before the process has it: the
        // kinds of request, and how many.
        let net = net.map(|mut id| {
            if let Some(methods) = &config.grants.net_methods {
                let methods: Vec<String> = methods.iter().cloned().collect();
                id = broker.narrow_methods(id, &methods);
                broker.by_operator(id);
            }
            if let Some(requests) = config.grants.net_requests {
                id = broker.meter(id, requests);
                broker.by_operator(id);
            }
            id
        });
        let net = match (net, config.net_requests) {
            (Some(id), Some(requests)) => Some(broker.meter(id, requests)),
            (net, _) => net,
        };
        Ok(Session {
            host,
            broker,
            fs,
            net,
            env: config.env,
            principal: config.principal,
            calls: 0,
            stopped: None,
        })
    }

    /// How many calls the session has answered.
    #[must_use]
    pub fn calls(&self) -> u64 {
        self.calls
    }

    /// Why the session stopped, if it has.
    #[must_use]
    pub fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    /// Who the session acts as.
    #[must_use]
    pub fn principal(&self) -> &Principal {
        &self.principal
    }

    /// End the session, giving back its host — a recorder to finish, or a replay to
    /// ask whether it parted from its record.
    pub fn into_host(self) -> H {
        self.host
    }

    // --- Files ---------------------------------------------------------------------

    /// Read a file.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn read(&mut self, path: &str) -> Result<String, CallError> {
        let real = self.reach_path("Fs.read", path, false)?;
        let answer = self.host.fs_read(&real);
        self.answered(answer)
    }

    /// Write a file, replacing what it held.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn write(&mut self, path: &str, text: &str) -> Result<(), CallError> {
        let real = self.reach_path("Fs.write", path, true)?;
        let answer = self.host.fs_write(&real, text);
        self.answered(answer)
    }

    /// The names in a directory.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn list(&mut self, path: &str) -> Result<Vec<String>, CallError> {
        let real = self.reach_path("Fs.list", path, false)?;
        let answer = self.host.fs_list(&real);
        self.answered(answer)
    }

    /// Whether a file or directory is there.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn exists(&mut self, path: &str) -> Result<bool, CallError> {
        let real = self.reach_path("Fs.exists", path, false)?;
        let there = self.host.fs_exists(&real);
        self.answered(Ok(there))
    }

    /// Where a path really is, once the broker has admitted it both as written and as
    /// it resolves — the order a Wyrd run follows: the path as written is checked before
    /// the filesystem is asked anything about it.
    fn reach_path(
        &mut self,
        operation: &str,
        written: &str,
        write: bool,
    ) -> Result<PathBuf, CallError> {
        self.live()?;
        let Some(id) = self.fs else {
            let flag = if write {
                "--grant fs.write=<path>"
            } else {
                "--grant fs.read=<path>"
            };
            return Err(self.refuse(
                format!("`{operation}` needs a filesystem, and the session was granted none"),
                Some(flag.to_string()),
            ));
        };
        let place = self.host.fs_locate(written);
        let as_written = self.broker.check(
            id,
            Access::Written {
                place: &place,
                written,
                write,
            },
        );
        as_written.map_err(|denial| self.deny(&denial))?;
        self.tell(operation, written, Some(id));
        let resolved = self.host.fs_resolve(written);
        self.halted()?;
        let real = match resolved {
            Ok(real) => real,
            Err(why) => {
                return Err(self.refuse(format!("`{written}` cannot be resolved: {why}"), None))
            }
        };
        let access = Access::Path {
            real: &real,
            written,
            write,
        };
        let authorized = self.broker.authorize(id, access);
        authorized.map_err(|denial| self.deny(&denial))?;
        Ok(real)
    }

    // --- The network -----------------------------------------------------------------

    /// An HTTP `GET`, with the headers given. A redirect is answered as it came, not
    /// followed: requesting where it points is another call, authorized like one.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn get(
        &mut self,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> Result<HttpResponse, CallError> {
        self.http("GET", url, headers, None)
    }

    /// An HTTP `POST` of `body`, with the headers given.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn post(
        &mut self,
        url: &str,
        body: &str,
        headers: Vec<(String, String)>,
    ) -> Result<HttpResponse, CallError> {
        self.http("POST", url, headers, Some(body.to_string()))
    }

    fn http(
        &mut self,
        method: &'static str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<String>,
    ) -> Result<HttpResponse, CallError> {
        self.live()?;
        let operation = if method == "POST" {
            "Net.post"
        } else {
            "Net.get"
        };
        let Some(id) = self.net else {
            return Err(self.refuse(
                format!("`{operation}` needs a network, and the session was granted none"),
                Some("--grant net=<host>".to_string()),
            ));
        };
        let parsed = Url::parse(url)
            .map_err(|why| CallError::Failed(format!("`{url}` is not a usable URL: {why}")))?;
        for (name, value) in &headers {
            if let Some(problem) = wyrd_eval::header_problem(name, value) {
                return Err(CallError::Failed(problem));
            }
        }
        // What kind of request it is, and then where it goes.
        let allowed = self.broker.check(id, Access::Method { method });
        allowed.map_err(|denial| self.deny(&denial))?;
        let access = Access::Host {
            host: &parsed.host,
            port: Some(parsed.port),
        };
        let authorized = self.broker.authorize(id, access);
        authorized.map_err(|denial| self.deny(&denial))?;
        self.tell(operation, url, Some(id));
        let answer = self.host.http(&HttpRequest {
            method,
            url: parsed.to_string(),
            headers,
            body,
        });
        self.answered(answer)
    }

    // --- Ambient: the environment and the clock --------------------------------------

    /// An environment variable the operator let the session see: the value they gave,
    /// or the real one passed through. Any other variable does not exist for it (§13.8).
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn env(&mut self, name: &str) -> Result<Option<String>, CallError> {
        self.live()?;
        match self.env.get(name).cloned() {
            None => Ok(None),
            Some(Some(value)) => self.answered(Ok(Some(value))),
            Some(None) => {
                self.tell("env.get", name, None);
                let value = self.host.env(name);
                self.answered(Ok(value))
            }
        }
    }

    /// The real time, in milliseconds since the Unix epoch.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn now(&mut self) -> Result<i64, CallError> {
        self.live()?;
        self.tell("clock.now", "", None);
        let now = self.host.now_ms();
        self.answered(Ok(now))
    }

    /// Wait `ms` milliseconds — for real when live, not again on replay.
    ///
    /// # Errors
    ///
    /// See [`CallError`].
    pub fn sleep(&mut self, ms: u64) -> Result<(), CallError> {
        self.live()?;
        if ms > MAX_SLEEP_MS {
            return Err(CallError::Failed(format!(
                "a wait is at most {MAX_SLEEP_MS} ms, not {ms}"
            )));
        }
        self.tell("clock.sleep", "", None);
        self.host.sleep_ms(ms);
        self.answered(Ok(()))
    }

    // --- The process's own tools -----------------------------------------------------

    /// Call one of the process's own tools through the session, so the call and its
    /// answer are journaled: live, `run` runs it; replayed, the record answers and `run`
    /// is never called. What the tool does inside is the process's own, which the
    /// broker does not see (§15.4).
    ///
    /// # Errors
    ///
    /// The tool's own failure as [`CallError::Failed`]; otherwise see [`CallError`].
    pub fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, CallError> {
        self.live()?;
        if name.is_empty() {
            return Err(CallError::Failed("a tool needs a name".to_string()));
        }
        self.tell("tool", name, None);
        let answer = self.host.tool(name, args, run);
        self.answered(answer)
    }

    // --- Evidence --------------------------------------------------------------------

    /// Cite a file another tool made as evidence, such as a Kinescope bundle or a
    /// gatecheck report (M31.6). It is reached as [`Session::read`] reaches a file, under
    /// the same grants and checks, and a citation outside them is refused as a read is.
    /// The journal records its kind, its path as written, its size, and its BLAKE3 and
    /// SHA-256 hashes, never its bytes. Replayed, the record answers and nothing is
    /// read, so a session replays where its evidence is gone.
    ///
    /// # Errors
    ///
    /// A kind that is not a name ([`kind_problem`]), or a file that is not there, as
    /// [`CallError::Failed`]; otherwise see [`CallError`].
    pub fn cite(&mut self, path: &str, kind: &str) -> Result<Evidence, CallError> {
        self.live()?;
        if let Some(problem) = kind_problem(kind) {
            return Err(CallError::Failed(problem));
        }
        let real = self.reach_path("Fs.cite", path, false)?;
        let answer = self.host.cite(&Citation {
            path: path.to_string(),
            real,
            kind: kind.to_string(),
        });
        self.answered(answer)
    }

    // --- Bookkeeping -----------------------------------------------------------------

    /// Refuse every call once the session has stopped.
    fn live(&self) -> Result<(), CallError> {
        match &self.stopped {
            Some(reason) => Err(CallError::Stopped(reason.clone())),
            None => Ok(()),
        }
    }

    /// Stop if the host says the session has to: a replay that parted from its record,
    /// a journal that can no longer be written.
    fn halted(&mut self) -> Result<(), CallError> {
        match self.host.halted() {
            Some(reason) => {
                self.stopped = Some(reason.clone());
                Err(CallError::Stopped(reason))
            }
            None => Ok(()),
        }
    }

    /// A call the host answered: counted, unless the session has to stop.
    fn answered<T>(&mut self, answer: Result<T, String>) -> Result<T, CallError> {
        self.halted()?;
        self.calls += 1;
        answer.map_err(CallError::Failed)
    }

    fn deny(&mut self, denial: &Denial) -> CallError {
        self.refuse(denial.to_string(), denial.grant_flag())
    }

    /// A refusal ends the session.
    fn refuse(&mut self, message: String, grant: Option<String>) -> CallError {
        self.stopped = Some(format!("a call was denied: {message}"));
        CallError::Denied { message, grant }
    }

    /// Tell the host what the interactions that follow are for: the operation, what the
    /// process named, the capability's lineage, and who is acting (§13.4).
    fn tell(&mut self, operation: &str, target: &str, capability: Option<CapId>) {
        let authority = capability.map_or_else(Vec::new, |id| self.broker.lineage(id));
        // A process's calls between operations are its own, unseen: no call chain.
        self.host.provenance(&Provenance {
            operation: operation.to_string(),
            target: target.to_string(),
            authority,
            principal: self.principal.to_string(),
            ..Provenance::default()
        });
    }
}

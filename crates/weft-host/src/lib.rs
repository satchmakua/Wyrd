//! Weft's host: the real world behind a Wyrd run's capabilities.
//!
//! This is the one crate that performs I/O on a program's behalf. The interpreter
//! (`wyrd-eval`) holds no authority of its own (§9.4): it reaches the filesystem, the
//! network, the environment, and the clock only through a [`wyrd_eval::Host`], and
//! only after the broker has authorized the operation. [`RealHost`] is that host for
//! an ordinary run.
//!
//! What it decides, and what it does not:
//!
//! - It **does not decide what is permitted.** The broker does, against the operator's
//!   grants. The host is asked only once an operation is authorized.
//! - It **does decide where a path really is** ([`RealHost::fs_resolve`]): every
//!   symbolic link and `..` resolved, so that the broker's question — is this beneath
//!   a granted directory? — is asked of the file that would actually be touched, and
//!   the operation is then performed on that same resolved location.
//!
//! The threat this is built for is the program: code that may be machine-written, or
//! steered by its input, reaching for something it was not granted. A program has no
//! operation that makes a link or moves a directory, so it cannot change where a path
//! leads between the check and the use. Another process that can write inside a
//! granted directory could, and is not defended against here: that process already
//! holds more authority than the program.

mod fs;
mod http;
mod model;
pub mod seal;

pub use http::{Credential, DEFAULT_TIMEOUT};
pub use model::DEFAULT_MODEL_TIMEOUT;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wyrd_eval::{Citation, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall};

/// The size and the BLAKE3 and SHA-256 hashes of the file at `path` (M31.6): what a
/// citation records, and what `wyrd journal verify --evidence` computes again to check
/// one. The file is read in pieces, never whole.
///
/// # Errors
///
/// Returns why the file cannot be hashed, in the fixed words the host uses for any
/// file (`not found`, `is a directory`).
pub fn digest(path: &Path) -> Result<Evidence, String> {
    fs::digest(path)
}

/// The real world: this machine's filesystem, the network, the process environment,
/// and the system clock.
#[derive(Debug)]
pub struct RealHost {
    /// Where relative paths start.
    cwd: PathBuf,
    agent: ureq::Agent,
    /// The same client with a model call's patience: an answer may be long in coming.
    model_agent: ureq::Agent,
    /// Secrets attached to requests to the services they are for; never shown to the
    /// program.
    credentials: Vec<Credential>,
}

impl RealHost {
    /// A host whose relative paths start at the process's current directory.
    ///
    /// # Errors
    ///
    /// Returns the error from reading the current directory.
    pub fn new() -> std::io::Result<Self> {
        Ok(Self::in_dir(std::env::current_dir()?))
    }

    /// A host whose relative paths start at `dir`, which should be absolute.
    #[must_use]
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        RealHost {
            cwd: dir.into(),
            agent: http::agent(DEFAULT_TIMEOUT),
            model_agent: http::agent(DEFAULT_MODEL_TIMEOUT),
            credentials: Vec::new(),
        }
    }

    /// How long one request may take, connecting to the last byte, in place of
    /// [`DEFAULT_TIMEOUT`].
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.agent = http::agent(timeout);
        self
    }

    /// How long one model call may take, connecting to the last byte, in place of
    /// [`DEFAULT_MODEL_TIMEOUT`].
    #[must_use]
    pub fn with_model_timeout(mut self, timeout: Duration) -> Self {
        self.model_agent = http::agent(timeout);
        self
    }

    /// Attach these credentials to the requests they apply to.
    #[must_use]
    pub fn with_credentials(mut self, credentials: Vec<Credential>) -> Self {
        self.credentials = credentials;
        self
    }
}

impl Host for RealHost {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        fs::locate(&self.cwd, path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        fs::resolve(&self.cwd, path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        fs::read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        fs::write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        fs::list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        fs::exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        http::request(&self.agent, request, &self.credentials)
    }

    /// One request to the endpoint the call names, written as its provider's API
    /// takes it. The credential for that endpoint is attached as for any request.
    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        let request = model::request(call)?;
        let response = http::request(&self.model_agent, &request, &self.credentials)?;
        model::answer(&response)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn now_ms(&mut self) -> i64 {
        // A clock set before 1970 reads as the epoch rather than failing the run.
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            })
    }

    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// The tool is the embedding process's own code: the real host runs it as it is.
    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    /// The file is read and hashed where the broker admitted it.
    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        fs::digest(&citation.real)
    }
}

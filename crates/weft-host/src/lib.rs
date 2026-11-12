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

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use wyrd_eval::{Host, HttpRequest, HttpResponse};

/// The real world: this machine's filesystem, the network, the process environment,
/// and the system clock.
#[derive(Debug)]
pub struct RealHost {
    /// Where relative paths start.
    cwd: PathBuf,
    agent: ureq::Agent,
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
            agent: http::agent(),
        }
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
        http::request(&self.agent, request)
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
}

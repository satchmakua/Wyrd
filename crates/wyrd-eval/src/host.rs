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

use std::path::{Path, PathBuf};

/// One HTTP request, to be made as written: no redirects followed, nothing added but
/// what the transport needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    /// `GET` or `POST`.
    pub method: &'static str,
    /// An absolute URL, already parsed and rebuilt (see [`crate::url`]).
    pub url: String,
    /// Header names and values, in order.
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// One HTTP response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Header names, lower-case, and values, in order.
    pub headers: Vec<(String, String)>,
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

    /// The real value of an environment variable, if it is set.
    fn env(&mut self, name: &str) -> Option<String>;

    /// The real time, in milliseconds since the Unix epoch.
    fn now_ms(&mut self) -> i64;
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

    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }

    fn now_ms(&mut self) -> i64 {
        0
    }
}

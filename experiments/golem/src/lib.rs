//! Weft's run as a Golem agent: an experiment (README.md beside this crate).
//!
//! The parser, the checker, the interpreter with its broker, and the journal are linked
//! into this agent as a library (`weft-component`), and the run's `Host` is answered with
//! WASI: the agent's own filesystem, environment, and clocks. Golem records each of those
//! calls in its oplog, as it does every host call an agent makes. So a run made here is
//! recorded twice: by Weft, as the operations its broker authorized, and by Golem, as the
//! calls the agent made to its host. The experiment asks what the second record adds, and
//! whether Golem's replay of the agent rebuilds the first exactly.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use golem_rust::{agent_definition, agent_implementation};
use weft_component::{Answer, Request};
use weft_journal::Monotonic;
use wyrd_eval::{Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall};

/// The stack the agent's code runs on, as `.cargo/config.toml` links it.
const STACK: usize = 64 * 1024 * 1024;

/// An agent that makes Weft runs and keeps the journal of the last one.
#[agent_definition]
pub trait WeftRun {
    fn new(name: String) -> Self;

    /// Make the run a `weft.run.v0` request asks for, and answer as Weft's component
    /// answers: the run's outcome, and its journal's summary.
    fn run(&mut self, request: String) -> String;

    /// The journal the last run recorded, as it recorded it.
    fn journal(&self) -> String;
}

struct WeftRunAgent {
    journal: Vec<u8>,
}

#[agent_implementation]
impl WeftRun for WeftRunAgent {
    fn new(_name: String) -> Self {
        WeftRunAgent {
            journal: Vec::new(),
        }
    }

    fn run(&mut self, request: String) -> String {
        let answer = match serde_json::from_str::<Request>(&request) {
            Ok(request) => {
                self.journal.clear();
                weft_component::run(
                    request,
                    &mut Wasi,
                    &mut self.journal,
                    Box::new(Monotonic::new()),
                    Some(STACK),
                )
            }
            Err(e) => Answer::not_made(format!("the request could not be read: {e}")),
        };
        serde_json::to_string(&answer).unwrap_or_default()
    }

    fn journal(&self) -> String {
        String::from_utf8_lossy(&self.journal).into_owned()
    }
}

/// The world a run reaches from inside the agent: the agent's own filesystem, its
/// environment, and its clocks, each through WASI.
#[derive(Debug)]
struct Wasi;

/// Where relative paths start: the root of the agent's filesystem.
fn root() -> &'static Path {
    Path::new("/")
}

fn failed(error: &std::io::Error) -> String {
    error.to_string()
}

impl Host for Wasi {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(root(), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        // WASI has no call that says where a link leads, and nothing in an agent's
        // filesystem makes one, so where a path points as written is where it is.
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        std::fs::read_to_string(real).map_err(|e| failed(&e))
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        if let Some(parent) = real.parent() {
            std::fs::create_dir_all(parent).map_err(|e| failed(&e))?;
        }
        std::fs::write(real, text).map_err(|e| failed(&e))
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(real).map_err(|e| failed(&e))? {
            let entry = entry.map_err(|e| failed(&e))?;
            let mut name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                name.push('/');
            }
            names.push(name);
        }
        names.sort();
        Ok(names)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        real.exists()
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        Err("this agent makes no requests".to_string())
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err("this agent calls no model".to_string())
    }

    fn env(&mut self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn now_ms(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            })
    }

    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn tool(
        &mut self,
        name: &str,
        _args: &str,
        _run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        Err(format!("a run in this agent has no tool `{name}`"))
    }

    fn cite(
        &mut self,
        citation: &wyrd_eval::Citation,
    ) -> Result<wyrd_eval::Evidence, String> {
        Err(format!("a run in this agent cites nothing, not `{}`", citation.path))
    }
}

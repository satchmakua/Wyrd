//! Weft's run as a WebAssembly component (M23, ADR-0024).
//!
//! Built for `wasm32-unknown-unknown`, this crate is a component: the parser, the
//! checker, the interpreter with its broker, and the journal, with one export, `run`,
//! and imports that are exactly the world a run reaches — the `Host` trait — and the
//! sink its journal is written to (`wit/weft.wit`). Nothing in it can reach anything
//! else: the target has no system interface, so a component built from it imports what
//! the world declares and nothing more. Built for anything else, a WASI target included,
//! the crate is the same run as a library: that is where the request and the answer are
//! defined for the host that runs the component (`weft-wasmtime`), and how a program
//! that speaks WASI embeds the run itself.

use std::collections::BTreeMap;
use std::io::Write;

use serde::{Deserialize, Serialize};
use weft_journal::{RecordSummary, Recorder, Recording, Stopwatch};
use wyrd_eval::{Grants, Host, Outcome, Principal, RunConfig};

/// The schema of a request and its answer.
pub const SCHEMA: &str = "weft.run.v0";

/// A run, as the component is asked for it: the program, and what it runs under, as an
/// operator gives it to `wyrd run` (§9.4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The request's schema: [`SCHEMA`].
    pub schema: String,
    /// The program's source text.
    pub source: String,
    /// The function the run starts at.
    pub entry: String,
    /// The seed the run's randomness is drawn from.
    pub seed: u64,
    /// The most steps the run may take.
    pub max_steps: u64,
    /// The grants, as the operator wrote them.
    pub grants: Vec<String>,
    /// Each environment variable the program may see, with the value the operator gave
    /// it, or `None` to pass the host's real value through.
    pub env: Vec<(String, Option<String>)>,
    /// Whether `clock.sleep` waits for real, as `--real-clock` makes it; otherwise it moves
    /// the virtual clock.
    pub real_clock: bool,
    /// Where the clock starts, in milliseconds since the Unix epoch.
    pub clock_start_ms: i64,
    /// Who the run acts as (§9.5).
    pub principal: Principal,
    /// Record the run: the header its journal begins with. `None` runs it unrecorded.
    pub recording: Option<Recording>,
}

/// What the component answers: what the run came to, or why it was not made, and the
/// journal it recorded, if it recorded one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// The answer's schema: [`SCHEMA`].
    pub schema: String,
    /// What the run came to, or why it was not made.
    pub outcome: Result<Outcome, String>,
    /// The journal the run recorded, if it was recorded.
    pub recorded: Option<RecordSummary>,
}

impl Answer {
    /// A run that was not made, and why.
    #[must_use]
    pub fn not_made(why: impl Into<String>) -> Self {
        Answer {
            schema: SCHEMA.to_string(),
            outcome: Err(why.into()),
            recorded: None,
        }
    }
}

/// Make the run `request` asks for, reaching the world through `host` only as far as
/// its grants allow, and, if it asks to be recorded, writing its journal to `journal`
/// timed by `watch`. `stack` is the size of the stack the run is on, where it is not a
/// thread of its own (§9.4, M23).
///
/// Checking comes first, as it does in `wyrd run`: the interpreter's one-shot
/// resumption is sound only for a program the checker accepted (§9.7).
pub fn run<W: Write + Send>(
    request: Request,
    host: &mut (dyn Host + Send),
    journal: W,
    watch: Box<dyn Stopwatch>,
    stack: Option<usize>,
) -> Answer {
    if request.schema != SCHEMA {
        return Answer::not_made(format!(
            "the request is `{}`, and this component answers `{SCHEMA}`",
            request.schema
        ));
    }
    let parsed = wyrd_syntax::parse(&request.source);
    let checked = wyrd_check::check_module(&parsed.module);
    if let Some(first) = parsed
        .diagnostics
        .iter()
        .chain(checked.diagnostics.iter())
        .next()
    {
        return Answer::not_made(format!(
            "the program is rejected: error[{}]: {}",
            first.code, first.message
        ));
    }
    let grants = match Grants::parse(&request.grants) {
        Ok(grants) => grants,
        Err(why) => return Answer::not_made(why),
    };
    let config = RunConfig {
        seed: request.seed,
        clock_start_ms: request.clock_start_ms,
        step_limit: request.max_steps,
        stack_bytes: stack,
        effect_bound: checked
            .effects_of(&request.entry)
            .map(|row| row.to_vec().into_iter().collect()),
        grants,
        env: request.env.into_iter().collect::<BTreeMap<_, _>>(),
        real_clock: request.real_clock,
        principal: request.principal,
        ..RunConfig::default()
    };
    let module = &parsed.module;
    let entry = &request.entry;
    let Some(recording) = request.recording else {
        let outcome = wyrd_eval::run_in_world(module, entry, config, host);
        return Answer {
            schema: SCHEMA.to_string(),
            outcome: Ok(Outcome::of(&outcome)),
            recorded: None,
        };
    };
    let mut recorder = match Recorder::start_with(host, journal, recording, watch) {
        Ok(recorder) => recorder,
        Err(e) => return Answer::not_made(format!("the journal could not be begun: {e}")),
    };
    let outcome = wyrd_eval::run_in_world(module, entry, config, &mut recorder);
    match recorder.finish(&outcome) {
        Ok((_, summary)) => Answer {
            schema: SCHEMA.to_string(),
            outcome: Ok(Outcome::of(&outcome)),
            recorded: Some(summary),
        },
        Err(e) => Answer::not_made(format!("the run's journal could not be completed: {e}")),
    }
}

/// The component: the export, and the imports behind the `Host` trait. Only for a
/// target with no system interface: on one with WASI, the embedding program is the
/// component, and its own world is the host.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod component {
    use std::io;
    use std::path::{Path, PathBuf};

    use weft_journal::Stopwatch;
    use wyrd_eval::{Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall, Price};

    use super::{Answer, Request};

    /// The canonical ABI's glue, generated from `wit/weft.wit`, and the export that
    /// calls [`Weft`]: wit-bindgen's own code, the one place this crate allows `unsafe`.
    #[allow(unsafe_code, clippy::pedantic, missing_debug_implementations)]
    mod bindings {
        wit_bindgen::generate!({ world: "weft", path: "wit" });
        use super::Weft;
        export!(Weft with_types_in self);
    }

    use bindings::weft::run::{host, journal};

    /// The stack the component's code runs on: its size is set when it is linked
    /// (`build.rs`), and the interpreter's guard is sized from it.
    const STACK: usize = match usize::from_str_radix(env!("WEFT_STACK_BYTES"), 10) {
        Ok(bytes) => bytes,
        Err(_) => panic!("WEFT_STACK_BYTES is a number of bytes"),
    };

    struct Weft;

    impl bindings::Guest for Weft {
        fn run(request: String) -> String {
            let answer = match serde_json::from_str::<Request>(&request) {
                // Buffered, so a record crosses to the host once, when the recorder
                // flushes it, which it does after every record.
                Ok(request) => super::run(
                    request,
                    &mut World,
                    io::BufWriter::new(Sink),
                    Box::new(Lent),
                    Some(STACK),
                ),
                Err(e) => Answer::not_made(format!("the request could not be read: {e}")),
            };
            serde_json::to_string(&answer).unwrap_or_else(|e| {
                format!(
                    "{{\"schema\":\"{}\",\"outcome\":{{\"Err\":\"the answer could not be written: {e}\"}},\"recorded\":null}}",
                    super::SCHEMA
                )
            })
        }
    }

    /// The world outside the run: each call is one of the component's imports.
    #[derive(Debug)]
    struct World;

    /// A path as the host wrote it, back to the host as it was written.
    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    impl Host for World {
        fn fs_locate(&mut self, path: &str) -> PathBuf {
            PathBuf::from(host::fs_locate(path))
        }

        fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
            host::fs_resolve(path).map(PathBuf::from)
        }

        fn fs_read(&mut self, real: &Path) -> Result<String, String> {
            host::fs_read(&text(real))
        }

        fn fs_write(&mut self, real: &Path, text_written: &str) -> Result<(), String> {
            host::fs_write(&text(real), text_written)
        }

        fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
            host::fs_list(&text(real))
        }

        fn fs_exists(&mut self, real: &Path) -> bool {
            host::fs_exists(&text(real))
        }

        fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
            let request = host::HttpRequest {
                method: request.method.to_string(),
                url: request.url.clone(),
                headers: request.headers.clone(),
                body: request.body.clone(),
            };
            host::http(&request).map(|response| HttpResponse {
                status: response.status,
                headers: response.headers,
                body: response.body,
            })
        }

        fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
            let call = host::ModelCall {
                provider: call.provider.clone(),
                model: call.model.clone(),
                endpoint: call.endpoint.clone(),
                system: call.system.clone(),
                prompt: call.prompt.clone(),
                max_tokens: call.max_tokens,
                price: call
                    .price
                    .map(|Price { input, output }| host::Price { input, output }),
            };
            host::model(&call).map(|answer| ModelAnswer {
                text: answer.text,
                input_tokens: answer.input_tokens,
                output_tokens: answer.output_tokens,
                stop: answer.stop,
            })
        }

        fn env(&mut self, name: &str) -> Option<String> {
            host::env(name)
        }

        fn now_ms(&mut self) -> i64 {
            host::now_ms()
        }

        fn sleep_ms(&mut self, ms: u64) {
            host::sleep_ms(ms);
        }

        fn tool(
            &mut self,
            name: &str,
            _args: &str,
            _run: &mut dyn FnMut() -> Result<String, String>,
        ) -> Result<String, String> {
            // A Wyrd run never calls a tool: tools are a process's, through a session.
            Err(format!("a run inside the component has no tool `{name}`"))
        }

        fn cite(&mut self, citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
            // Nor cites evidence: a process does, through a session (M31.6).
            Err(format!(
                "a run inside the component cites nothing, not `{}`",
                citation.path
            ))
        }
    }

    /// The journal's bytes, handed to the host as they are written.
    #[derive(Debug)]
    struct Sink;

    impl io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            journal::write(buf).map_err(io::Error::other)?;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            journal::flush().map_err(io::Error::other)
        }
    }

    /// The clock the host lends the recorder: the component has none of its own.
    #[derive(Debug)]
    struct Lent;

    impl Stopwatch for Lent {
        fn now_us(&mut self) -> u64 {
            journal::elapsed_us()
        }
    }
}

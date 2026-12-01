//! Runs Weft's component under Wasmtime (M23, ADR-0024).
//!
//! The component (`weft-component`) is the parser, the checker, the interpreter with
//! its broker, and the journal, built for WebAssembly. A run made inside it reaches the
//! world only through the component's imports, and this crate answers each one with a
//! [`Host`] — the same trait a run in this process reaches the world through. So the
//! broker that decides what a run may do is the component's, and the host out here
//! only carries out what it was asked; the journal is the component's record, written
//! here as the component writes it.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store};
use weft_component::{Answer, Request};
use wyrd_eval::{Host, HttpRequest, ModelCall, Price};

/// The bindings Wasmtime generates for the component's world (`weft.wit`).
mod bindings {
    wasmtime::component::bindgen!({ world: "weft", path: "../weft-component/wit" });
}

use bindings::weft::run::{host as world, journal};

/// The native stack the component's code may use. A tree-walking interpreter recurses
/// natively, and compiled WebAssembly keeps its frames on the native stack, so this is
/// sized for the interpreter's depth limit, as its own thread is (`wyrd_eval`).
const WASM_STACK: usize = 512 * 1024 * 1024;

/// The thread the component runs on: its code's stack, and room for the host's.
const THREAD_STACK: usize = WASM_STACK + 64 * 1024 * 1024;

/// A component, compiled and ready to run.
pub struct Weft {
    engine: Engine,
    component: Component,
    /// The BLAKE3 hash of the component that runs, which names it.
    pub hash: String,
    /// What it imports, by name: all it can reach.
    pub imports: Vec<String>,
    /// How long making it ready took: encoding a core module as a component, and
    /// compiling it.
    pub compiled_in: Duration,
}

impl std::fmt::Debug for Weft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Weft")
            .field("hash", &self.hash)
            .field("imports", &self.imports)
            .finish_non_exhaustive()
    }
}

/// How many times a run crossed out of the component: calls to the world, and to the
/// journal's sink and clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Crossed {
    /// Calls to the world, through the host interface.
    pub host: u64,
    /// Calls to the journal's sink and clock.
    pub journal: u64,
}

/// A run made inside the component, and what it was made with, handed back.
#[derive(Debug)]
pub struct Ran<H, W> {
    /// The component's answer, or why there is none: a trap, or an answer that could
    /// not be read.
    pub answer: Result<Answer, String>,
    /// The host the run was made with.
    pub host: H,
    /// The journal's sink, with what the run wrote to it.
    pub journal: W,
    /// How many times the run crossed out of the component.
    pub crossed: Crossed,
}

impl Weft {
    /// Make a component ready to run, from its bytes: a component, or the core module
    /// the guest crate builds for `wasm32-unknown-unknown`, which carries its world and
    /// is encoded as a component here.
    ///
    /// # Errors
    ///
    /// Returns why the bytes are not a component that can run: not WebAssembly, a core
    /// module with no world, or one that does not compile.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let started = Instant::now();
        let component = if bytes.get(4..8) == Some(&[1, 0, 0, 0]) {
            let mut encoder = wit_component::ComponentEncoder::default();
            encoder.validate(true);
            encoder
                .module(bytes)
                .map_err(|e| format!("the module is not Weft's component: {e:#}"))?;
            encoder
                .encode()
                .map_err(|e| format!("the module could not be made a component: {e:#}"))?
        } else {
            bytes.to_vec()
        };
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.max_wasm_stack(WASM_STACK);
        // No run is asynchronous, so no asynchronous stack is ever made; Wasmtime only
        // asks that one could hold the code's stack.
        config.async_stack_size(WASM_STACK);
        let engine = Engine::new(&config).map_err(|e| format!("Wasmtime would not start: {e}"))?;
        let compiled = Component::new(&engine, &component)
            .map_err(|e| format!("the component does not compile: {e:?}"))?;
        let imports = compiled
            .component_type()
            .imports(&engine)
            .map(|(name, _)| name.to_string())
            .collect();
        Ok(Weft {
            engine,
            component: compiled,
            hash: blake3::hash(&component).to_hex().to_string(),
            imports,
            compiled_in: started.elapsed(),
        })
    }

    /// Make the run `request` asks for inside the component, answering every call it
    /// makes to the world with `host` and writing its journal to `journal`, on a thread
    /// with the stack the component's code needs. The host and the journal come back
    /// with the answer.
    ///
    /// # Errors
    ///
    /// Returns why the run could not be started at all: its thread did not start, or
    /// the request could not be written.
    pub fn run<H, W>(&self, request: &Request, host: H, journal: W) -> Result<Ran<H, W>, String>
    where
        H: Host + Send + 'static,
        W: Write + Send + 'static,
    {
        let request = serde_json::to_string(request)
            .map_err(|e| format!("the request could not be written: {e}"))?;
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("weft-component".into())
                .stack_size(THREAD_STACK)
                .spawn_scoped(scope, move || self.call(&request, host, journal))
                .map_err(|e| format!("could not start the component's thread: {e}"))?
                .join()
                .map_err(|_| "the component's host panicked".to_string())
        })
    }

    /// One run, on this thread.
    fn call<H, W>(&self, request: &str, host: H, journal: W) -> Ran<H, W>
    where
        H: Host + Send + 'static,
        W: Write + Send + 'static,
    {
        let state = State {
            host,
            journal,
            started: Instant::now(),
            crossed: Crossed::default(),
        };
        let mut store = Store::new(&self.engine, state);
        let mut linker = Linker::new(&self.engine);
        let answer = bindings::Weft::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .and_then(|()| bindings::Weft::instantiate(&mut store, &self.component, &linker))
            .and_then(|weft| weft.call_run(&mut store, request))
            .map_err(|e| format!("the component stopped: {e:?}"))
            .and_then(|answer| {
                serde_json::from_str::<Answer>(&answer)
                    .map_err(|e| format!("the component's answer could not be read: {e}"))
            });
        let state = store.into_data();
        Ran {
            answer,
            host: state.host,
            journal: state.journal,
            crossed: state.crossed,
        }
    }
}

/// What a run inside the component reaches: the host that answers its calls to the
/// world, and the journal it writes.
struct State<H, W> {
    host: H,
    journal: W,
    started: Instant,
    crossed: Crossed,
}

/// A path as the component wrote it.
fn path(text: &str) -> &Path {
    Path::new(text)
}

/// A host's path, as text for the component.
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl<H: Host, W: Write> world::Host for State<H, W> {
    fn fs_locate(&mut self, written: String) -> String {
        self.crossed.host += 1;
        text(&self.host.fs_locate(&written))
    }

    fn fs_resolve(&mut self, written: String) -> Result<String, String> {
        self.crossed.host += 1;
        self.host.fs_resolve(&written).map(|real| text(&real))
    }

    fn fs_read(&mut self, real: String) -> Result<String, String> {
        self.crossed.host += 1;
        self.host.fs_read(path(&real))
    }

    fn fs_write(&mut self, real: String, contents: String) -> Result<(), String> {
        self.crossed.host += 1;
        self.host.fs_write(path(&real), &contents)
    }

    fn fs_list(&mut self, real: String) -> Result<Vec<String>, String> {
        self.crossed.host += 1;
        self.host.fs_list(path(&real))
    }

    fn fs_exists(&mut self, real: String) -> bool {
        self.crossed.host += 1;
        self.host.fs_exists(path(&real))
    }

    fn http(&mut self, request: world::HttpRequest) -> Result<world::HttpResponse, String> {
        self.crossed.host += 1;
        // The method a `Net` uses is one of a fixed few; anything else is not a request
        // the component's broker could have allowed.
        let method = wyrd_check::prelude::HTTP_METHODS
            .iter()
            .map(|(method, _)| *method)
            .find(|method| *method == request.method)
            .ok_or_else(|| format!("`{}` is not a method a run can use", request.method))?;
        let request = HttpRequest {
            method,
            url: request.url,
            headers: request.headers,
            body: request.body,
        };
        self.host
            .http(&request)
            .map(|response| world::HttpResponse {
                status: response.status,
                headers: response.headers,
                body: response.body,
            })
    }

    fn model(&mut self, call: world::ModelCall) -> Result<world::ModelAnswer, String> {
        self.crossed.host += 1;
        let call = ModelCall {
            provider: call.provider,
            model: call.model,
            endpoint: call.endpoint,
            system: call.system,
            prompt: call.prompt,
            max_tokens: call.max_tokens,
            price: call.price.map(|price| Price {
                input: price.input,
                output: price.output,
            }),
        };
        self.host.model(&call).map(|answer| world::ModelAnswer {
            text: answer.text,
            input_tokens: answer.input_tokens,
            output_tokens: answer.output_tokens,
            stop: answer.stop,
        })
    }

    fn env(&mut self, name: String) -> Option<String> {
        self.crossed.host += 1;
        self.host.env(&name)
    }

    fn now_ms(&mut self) -> i64 {
        self.crossed.host += 1;
        self.host.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.crossed.host += 1;
        self.host.sleep_ms(ms);
    }
}

impl<H: Host, W: Write> journal::Host for State<H, W> {
    fn write(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        self.crossed.journal += 1;
        self.journal.write_all(&bytes).map_err(|e| e.to_string())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.crossed.journal += 1;
        self.journal.flush().map_err(|e| e.to_string())
    }

    fn elapsed_us(&mut self) -> u64 {
        self.crossed.journal += 1;
        u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX)
    }
}

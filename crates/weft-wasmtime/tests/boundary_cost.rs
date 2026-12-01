//! What crossing out of the component costs (M23): the same runs made in this process
//! and inside Weft's component, against a host that answers from memory at once, so the
//! difference is the component's and not the world's.
//!
//! Ignored by default, because it measures time and wants an optimized build:
//!
//! ```text
//! cargo test --release -p weft-wasmtime --test boundary_cost -- --ignored --nocapture
//! ```
//!
//! The workloads:
//!
//! - **nothing at all** — what a run costs once, whatever it does: here, the
//!   interpreter's thread; inside, that and the component's thread and instance.
//! - **computation** — `fib(22)`, with no interaction: how fast the interpreter itself
//!   runs as WebAssembly.
//! - **a loop** — the reads' loop, building the same paths, with no reads.
//! - **env reads** — `COUNT` reads of an environment variable, each one crossing out to
//!   the host and back, with no path to check.
//! - **file reads** — `COUNT` files read through an `Fs`: each a path located (which
//!   crosses but is not recorded), resolved, and read, two interactions; unrecorded,
//!   and recorded to a sink, where the component also crosses out with each record.
//!
//! What an interaction adds inside is a read's difference less the loop's, over the
//! interactions: the crossing out and back, and the broker's and the recorder's share
//! of it done as WebAssembly. The arms alternate within a round, in an order that
//! rotates, and each figure is the median over rounds.

mod common;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use weft_component::{Request, SCHEMA};
use weft_journal::{Clock, Recorder, Recording};
use wyrd_eval::{Grants, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall, RunConfig};

const COUNT: usize = 2000;
const ROUNDS: usize = 7;

/// A world that answers from memory, at once.
#[derive(Clone)]
struct Memory {
    root: PathBuf,
}

impl Host for Memory {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(&self.root, path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        Ok("y".repeat(100))
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        true
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        Err("no network here".to_string())
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err("no model here".to_string())
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        Some("1".to_string())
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

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }
}

struct Workload {
    name: &'static str,
    source: String,
    grants: Vec<String>,
    env: Vec<(String, Option<String>)>,
    /// The interactions a run records.
    interactions: usize,
    recorded: bool,
}

impl Workload {
    fn recording(&self, root: &Path) -> Option<Recording> {
        self.recorded.then(|| Recording {
            policies: Vec::new(),
            labels: Vec::new(),
            clearances: Vec::new(),
            wyrd: "bench".to_string(),
            recorded_at_ms: 0,
            program_path: "bench.wy".to_string(),
            source: self.source.clone(),
            definitions: Vec::new(),
            entry: "main".to_string(),
            grants: self.grants.clone(),
            env: self.env.clone(),
            seed: 0,
            max_steps: 100_000_000,
            clock: Clock {
                real: false,
                start_ms: 0,
            },
            cwd: root.display().to_string(),
            principal: wyrd_eval::operator(),
            credentials: Vec::new(),
            process: None,
            durable: false,
        })
    }

    /// One run here.
    fn here(&self, root: &Path) -> Duration {
        let parsed = wyrd_syntax::parse(&self.source);
        let config = RunConfig {
            step_limit: 100_000_000,
            grants: Grants::parse(&self.grants).unwrap(),
            env: self.env.iter().cloned().collect(),
            effect_bound: wyrd_check::check_module(&parsed.module)
                .effects_of("main")
                .map(|row| row.to_vec().into_iter().collect()),
            ..RunConfig::default()
        };
        let mut host = Memory {
            root: root.to_path_buf(),
        };
        let started = Instant::now();
        if let Some(recording) = self.recording(root) {
            let mut recorder = Recorder::start(&mut host, io::sink(), recording).unwrap();
            let outcome = wyrd_eval::run_in_world(&parsed.module, "main", config, &mut recorder);
            outcome.as_ref().expect("the run finishes");
            recorder.finish(&outcome).unwrap();
        } else {
            wyrd_eval::run_in_world(&parsed.module, "main", config, &mut host)
                .expect("the run finishes");
        }
        started.elapsed()
    }

    /// One run inside the component.
    fn inside(&self, root: &Path) -> Duration {
        let request = Request {
            schema: SCHEMA.to_string(),
            source: self.source.clone(),
            entry: "main".to_string(),
            seed: 0,
            max_steps: 100_000_000,
            grants: self.grants.clone(),
            env: self.env.clone(),
            real_clock: false,
            clock_start_ms: 0,
            principal: wyrd_eval::operator(),
            recording: self.recording(root),
        };
        let host = Memory {
            root: root.to_path_buf(),
        };
        let started = Instant::now();
        let ran = common::weft().run(&request, host, io::sink()).unwrap();
        let elapsed = started.elapsed();
        match ran.answer.expect("an answer").outcome {
            Ok(wyrd_eval::Outcome::Finished(_)) => {}
            other => panic!("{}: {other:?}", self.name),
        }
        elapsed
    }

    /// The median run here, the median inside, and the median of a round's difference.
    fn measure(&self, root: &Path) -> (f64, f64, f64) {
        self.here(root);
        self.inside(root);
        let (mut here, mut inside, mut more) = (Vec::new(), Vec::new(), Vec::new());
        for round in 0..ROUNDS {
            let (a, b) = if round % 2 == 0 {
                let a = self.here(root);
                (a, self.inside(root))
            } else {
                let b = self.inside(root);
                (self.here(root), b)
            };
            here.push(ms(a));
            inside.push(ms(b));
            more.push(ms(b) - ms(a));
        }
        (median(here), median(inside), median(more))
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn workloads() -> Vec<Workload> {
    let reads = format!(
        "module bench
fn main(fs: Fs) -> Int uses {{ io.fs.read }} {{
    var i = 0
    var total = 0
    while i < {COUNT} {{
        total += fs.read(\"data/f\" ++ i ++ \".txt\").unwrap_or(\"\").len()
        i += 1
    }}
    total
}}"
    );
    let read = |recorded| Workload {
        name: if recorded {
            "file reads, recorded"
        } else {
            "file reads"
        },
        source: reads.clone(),
        grants: vec!["fs.read=data".to_string()],
        env: Vec::new(),
        interactions: 2 * COUNT + 1,
        recorded,
    };
    vec![
        Workload {
            name: "nothing at all",
            source: "module bench\nfn main() -> Int {\n    0\n}".to_string(),
            grants: Vec::new(),
            env: Vec::new(),
            interactions: 0,
            recorded: false,
        },
        Workload {
            name: "computation",
            source: "module bench\nfn fib(n: Int) -> Int {\n    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n}\nfn main() -> Int {\n    fib(22)\n}".to_string(),
            grants: Vec::new(),
            env: Vec::new(),
            interactions: 0,
            recorded: false,
        },
        Workload {
            name: "a loop",
            source: format!(
                "module bench
fn main() -> Int {{
    var i = 0
    var total = 0
    while i < {COUNT} {{
        total += (\"data/f\" ++ i ++ \".txt\").len()
        i += 1
    }}
    total
}}"
            ),
            grants: Vec::new(),
            env: Vec::new(),
            interactions: 0,
            recorded: false,
        },
        Workload {
            name: "env reads",
            source: format!(
                "module bench
fn main() -> Int uses {{ env }} {{
    var i = 0
    var total = 0
    while i < {COUNT} {{
        total += (\"data/f\" ++ i ++ \".txt\").len() + env.get(\"X\").unwrap_or(\"\").len()
        i += 1
    }}
    total
}}"
            ),
            grants: Vec::new(),
            env: vec![("X".to_string(), None)],
            interactions: COUNT,
            recorded: false,
        },
        read(false),
        read(true),
    ]
}

#[test]
#[ignore = "measures time; run with --release -- --ignored --nocapture"]
fn the_cost_of_crossing_out_of_the_component() {
    let root = std::env::temp_dir().join("weft-boundary-cost");
    std::fs::create_dir_all(root.join("data")).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let weft = common::weft();
    println!(
        "component {}: {:.0} ms to make ready",
        &weft.hash[..16],
        ms(weft.compiled_in)
    );
    println!("| workload | interactions | here | inside | inside − here | per interaction |");
    println!("|---|---|---|---|---|---|");
    let mut looped = 0.0;
    for workload in workloads() {
        let (here, inside, more) = workload.measure(&root);
        if workload.name == "a loop" {
            looped = more;
        }
        #[allow(clippy::cast_precision_loss)]
        let per = if workload.interactions == 0 {
            "—".to_string()
        } else {
            format!(
                "+{:.2} µs",
                (more - looped) * 1000.0 / workload.interactions as f64
            )
        };
        println!(
            "| {} | {} | {here:.2} ms | {inside:.2} ms | {more:+.2} ms | {per} |",
            workload.name, workload.interactions
        );
    }
}

//! What recording costs (G3, §18): the same I/O-bound runs, plain and recorded.
//!
//! Ignored by default, because it measures time and wants an optimized build:
//!
//! ```text
//! cargo test --release -p weft-journal --test overhead -- --ignored --nocapture
//! ```
//!
//! Two programs, each with a distinct payload per interaction so that storing a
//! payload once cannot flatter the numbers:
//!
//! - **http** — 2,000 GETs, each answered with its own body. Against a server on a
//!   loopback port, over a fresh connection each time, a request takes a fraction of a
//!   millisecond, where a request to a real service takes tens or hundreds, so the
//!   same recording cost is a far larger share here: loopback is the pessimistic case
//!   for an HTTP workload.
//! - **files** — reading 2,000 distinct 2 KiB files: 4,001 interactions, since each
//!   path is resolved before it is read, and the grant is resolved once at the start.
//!
//! Each runs against the real world, and against a host that answers the same shapes
//! from memory: with no I/O underneath for it to hide in, the recording cost per call
//! is read off without the noise of the network stack and the disk. A run that makes
//! no calls at all measures what recording costs once per run — creating the journal,
//! its header and its end — which the per-call figures otherwise carry a share of.
//!
//! Each run is made five ways: plain; recorded into a sink that discards the bytes,
//! which isolates the in-process cost (encoding, hashing); recorded to a file, which
//! adds writing it; and the same two for the T0 ledger (M28), which hashes every
//! payload and writes none. The five alternate within a round, in an order that
//! rotates from round to round, and the cost is the median over rounds of each
//! round's own difference, so drift in the machine's speed cancels instead of
//! landing on one side.

use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use weft_host::RealHost;
use weft_journal::{Clock, Recorder, Recording};
use wyrd_eval::{
    run_in_world, Grants, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall, RunConfig,
};
use wyrd_syntax::{parse, Module};

const COUNT: usize = 2000;
const ROUNDS: usize = 15;

/// The body of the `n`th response, as both the server and the memory host send it.
fn body(n: usize) -> String {
    format!("{{\"item\":{n},\"note\":\"{}\"}}", "x".repeat(200))
}

/// The text of the `n`th file read.
fn text(n: usize) -> String {
    format!("{n:04}{}", "y".repeat(2044))
}

/// A loopback server that answers every request with a body of its own.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let authority = listener.local_addr().expect("a local address").to_string();
    let served = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buffer = [0u8; 4096];
            let mut head = Vec::new();
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buffer[..n]),
                }
            }
            let body = body(served.fetch_add(1, Ordering::Relaxed));
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    authority
}

/// A world that answers from memory, at once, with what the real one would.
struct Memory {
    root: PathBuf,
    served: usize,
}

impl Host for Memory {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(&self.root, path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        self.served += 1;
        Ok(text(self.served))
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
        self.served += 1;
        let body = body(self.served);
        Ok(HttpResponse {
            status: 200,
            headers: vec![
                ("content-type".to_string(), "application/json".to_string()),
                ("content-length".to_string(), body.len().to_string()),
                ("connection".to_string(), "close".to_string()),
            ],
            body,
        })
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err("no model here".to_string())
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

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }
}

/// The program for a workload: `Some(true)` makes requests, `Some(false)` reads
/// files, and `None` does nothing at all.
fn program(net: Option<bool>, authority: &str) -> String {
    let Some(net) = net else {
        return "module bench\nfn main() {\n    0\n}".to_string();
    };
    if net {
        format!(
            "module bench
fn main(net: Net) uses {{ io.net }} {{
    var i = 0
    var total = 0
    while i < {COUNT} {{
        match net.get(\"http://{authority}/item/\" ++ i) {{
            Ok(response) -> {{ total += response.body.len() }},
            Err(why) -> {{ total += 0 }},
        }}
        i += 1
    }}
    total
}}"
        )
    } else {
        format!(
            "module bench
fn main(fs: Fs) uses {{ io.fs.read }} {{
    var i = 0
    var total = 0
    while i < {COUNT} {{
        total += fs.read(\"data/f\" ++ i ++ \".txt\").unwrap_or(\"\").len()
        i += 1
    }}
    total
}}"
        )
    }
}

/// How a run is made.
#[derive(Clone, Copy)]
enum Arm {
    Plain,
    Sink,
    File,
    LedgerSink,
    LedgerFile,
}

/// Every arm, in the order a round begins from.
const ARMS: [Arm; 5] = [
    Arm::Plain,
    Arm::Sink,
    Arm::File,
    Arm::LedgerSink,
    Arm::LedgerFile,
];

struct Bench<'a> {
    module: &'a Module,
    src: &'a str,
    dir: &'a Path,
    grants: &'a [String],
    journal: PathBuf,
    ledger: PathBuf,
}

impl Bench<'_> {
    fn config(&self) -> RunConfig {
        RunConfig {
            grants: Grants::parse(self.grants).expect("grants"),
            ..RunConfig::default()
        }
    }

    fn recording(&self) -> Recording {
        Recording {
            policies: Vec::new(),
            labels: Vec::new(),
            clearances: Vec::new(),
            durable: false,
            wyrd: "bench".to_string(),
            recorded_at_ms: 0,
            program_path: "bench.wy".to_string(),
            source: self.src.to_string(),
            definitions: Vec::new(),
            entry: "main".to_string(),
            grants: self.grants.to_vec(),
            env: Vec::new(),
            seed: 0,
            max_steps: 10_000_000,
            clock: Clock {
                real: false,
                start_ms: 0,
            },
            cwd: self.dir.display().to_string(),
            principal: wyrd_eval::operator(),
            credentials: Vec::new(),
            process: None,
        }
    }

    fn recorded<H: Host + Send, W: Write + Send>(&self, host: H, out: W) {
        let mut recorder = Recorder::start(host, out, self.recording()).expect("start");
        let outcome = run_in_world(self.module, "main", self.config(), &mut recorder);
        outcome.as_ref().expect("the run succeeds");
        recorder.finish(&outcome).expect("finish");
    }

    fn ledgered<H: Host + Send, W: Write + Send>(&self, host: H, out: W) {
        let mut ledger = Recorder::ledger(host, out, self.recording()).expect("start");
        let outcome = run_in_world(self.module, "main", self.config(), &mut ledger);
        outcome.as_ref().expect("the run succeeds");
        ledger.finish(&outcome).expect("finish");
    }

    /// One run, and how long it took — opening the journal included.
    fn once<H: Host + Send>(&self, arm: Arm, mut host: H) -> Duration {
        let started = Instant::now();
        match arm {
            Arm::Plain => {
                run_in_world(self.module, "main", self.config(), &mut host)
                    .expect("the run succeeds");
            }
            Arm::Sink => self.recorded(host, io::sink()),
            Arm::File => {
                let file = fs::File::create(&self.journal).expect("create the journal");
                self.recorded(host, BufWriter::new(file));
            }
            Arm::LedgerSink => self.ledgered(host, io::sink()),
            Arm::LedgerFile => {
                let file = fs::File::create(&self.ledger).expect("create the ledger");
                self.ledgered(host, BufWriter::new(file));
            }
        }
        started.elapsed()
    }

    /// The median plain run, its range, and the median cost of each other arm, in
    /// `ARMS` order after the plain one, all in milliseconds.
    fn measure<H: Host + Send>(&self, host: impl Fn() -> H) -> (f64, f64, f64, [f64; 4]) {
        // One of each first, to warm the caches and the connection path.
        for arm in ARMS {
            self.once(arm, host());
        }
        let mut plain = Vec::new();
        let mut costs: [Vec<f64>; 4] = Default::default();
        for round in 0..ROUNDS {
            let mut times = [0.0; ARMS.len()];
            for i in 0..ARMS.len() {
                let arm = ARMS[(i + round) % ARMS.len()];
                times[arm as usize] = ms(self.once(arm, host()));
            }
            plain.push(times[0]);
            for (cost, time) in costs.iter_mut().zip(&times[1..]) {
                cost.push(time - times[0]);
            }
        }
        let low = plain.iter().copied().fold(f64::INFINITY, f64::min);
        let high = plain.iter().copied().fold(0.0, f64::max);
        (median(plain), low, high, costs.map(median))
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[test]
#[ignore = "measures time; run with --release -- --ignored --nocapture"]
fn recording_overhead_on_io_bound_runs() {
    let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("overhead");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    for i in 0..COUNT {
        fs::write(dir.join("data").join(format!("f{i}.txt")), text(i)).unwrap();
    }
    let dir = fs::canonicalize(&dir).unwrap();
    let authority = serve();

    println!(
        "\n{:<17} {:>6} {:>18} {:>17} {:>17} {:>17} {:>17}",
        "workload",
        "calls",
        "plain ms (range)",
        "journal: encode",
        "+ write to file",
        "ledger: hash",
        "+ write to file"
    );
    for (name, net, real, calls) in [
        ("http, loopback", Some(true), true, COUNT),
        ("http, in memory", Some(true), false, COUNT),
        ("files, on disk", Some(false), true, 2 * COUNT + 1),
        ("files, in memory", Some(false), false, 2 * COUNT + 1),
        ("no calls at all", None, false, 0),
    ] {
        let src = program(net, &authority);
        let parsed = parse(&src);
        let grants = match net {
            Some(true) => vec![format!("net={authority}")],
            Some(false) => vec!["fs.read=data".to_string()],
            None => Vec::new(),
        };
        let bench = Bench {
            module: &parsed.module,
            src: &src,
            dir: &dir,
            grants: &grants,
            journal: dir.join("bench.wyj"),
            ledger: dir.join("bench.wyl"),
        };
        let (plain, low, high, [sink, file, ledger_sink, ledger_file]) = if real {
            bench.measure(|| RealHost::in_dir(&dir))
        } else {
            bench.measure(|| Memory {
                root: dir.clone(),
                served: 0,
            })
        };
        // A share of the plain run means something only when the plain run is I/O.
        #[allow(clippy::cast_precision_loss)]
        let cost = |extra: f64| {
            if calls == 0 {
                return format!("{extra:+.2} ms/run");
            }
            let per = format!("{:+.1} µs", extra * 1000.0 / calls as f64);
            if real {
                format!("{:+.1}% {per}", extra / plain * 100.0)
            } else {
                per
            }
        };
        println!(
            "{name:<17} {calls:>6} {:>18} {:>17} {:>17} {:>17} {:>17}",
            format!("{plain:.1} ({low:.0}-{high:.0})"),
            cost(sink),
            cost(file),
            cost(ledger_sink),
            cost(ledger_file),
        );
    }
    let size = |name: &str| fs::metadata(dir.join(name)).map_or(0, |m| m.len());
    println!(
        "(costs are per call; the last journal written was {} bytes, the last ledger {})",
        size("bench.wyj"),
        size("bench.wyl")
    );
}

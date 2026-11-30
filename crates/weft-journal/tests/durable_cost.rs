//! What a durable step costs (G4, §18, M22): the same runs plain, recorded, and
//! durable, against the real filesystem.
//!
//! Ignored by default, because it measures time and wants an optimized build:
//!
//! ```text
//! cargo test --release -p weft-journal --test durable_cost -- --ignored --nocapture
//! ```
//!
//! Two programs, each of `COUNT` steps:
//!
//! - **writes** — `COUNT` small files written, each an act. Each step is the path's
//!   resolution, the write's intent, and the write's event, and a durable run syncs the
//!   journal after each of the three.
//! - **reads** — `COUNT` files read, each an observation. Each step is the path's
//!   resolution and the read, and a durable run syncs the journal after each of the two.
//!
//! A recorded run hands each record to the operating system, which a process kill does
//! not lose; a durable run also waits for the disk, which the machine losing power does
//! not lose. The three ways alternate within a round, in an order that rotates, and each
//! cost is the median of a round's own difference from its plain run.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use weft_host::RealHost;
use weft_journal::{Clock, Recorder, Recording};
use wyrd_eval::{run_in_world, Grants, RunConfig};
use wyrd_syntax::{parse, Module};

const COUNT: usize = 200;
const ROUNDS: usize = 7;

/// A journal synced to the disk at each flush, as a durable run's is.
struct Synced(BufWriter<File>);

impl Write for Synced {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()?;
        self.0.get_ref().sync_data()
    }
}

#[derive(Clone, Copy)]
enum Arm {
    Plain,
    Recorded,
    Durable,
}

struct Bench<'a> {
    module: &'a Module,
    src: &'a str,
    dir: &'a Path,
    grants: Vec<String>,
}

impl Bench<'_> {
    fn config(&self) -> RunConfig {
        RunConfig {
            grants: Grants::parse(&self.grants).expect("grants"),
            ..RunConfig::default()
        }
    }

    fn recording(&self, durable: bool) -> Recording {
        Recording {
            policies: Vec::new(),
            labels: Vec::new(),
            clearances: Vec::new(),
            durable,
            wyrd: "bench".to_string(),
            recorded_at_ms: 0,
            program_path: "bench.wy".to_string(),
            source: self.src.to_string(),
            definitions: Vec::new(),
            entry: "main".to_string(),
            grants: self.grants.clone(),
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

    fn once(&self, arm: Arm) -> Duration {
        let host = RealHost::in_dir(self.dir);
        let journal = self.dir.join("run.wyj");
        let started = Instant::now();
        match arm {
            Arm::Plain => {
                let mut host = host;
                run_in_world(self.module, "main", self.config(), &mut host).expect("it runs");
            }
            Arm::Recorded => {
                let out = BufWriter::new(File::create(&journal).expect("a journal"));
                let mut recorder =
                    Recorder::start(host, out, self.recording(false)).expect("start");
                let outcome = run_in_world(self.module, "main", self.config(), &mut recorder);
                outcome.as_ref().expect("it runs");
                recorder.finish(&outcome).expect("finish");
            }
            Arm::Durable => {
                let out = Synced(BufWriter::new(File::create(&journal).expect("a journal")));
                let mut recorder = Recorder::start(host, out, self.recording(true)).expect("start");
                let outcome = run_in_world(self.module, "main", self.config(), &mut recorder);
                outcome.as_ref().expect("it runs");
                recorder.finish(&outcome).expect("finish");
            }
        }
        started.elapsed()
    }

    /// The median plain run, and the median cost of recording and of durability, per
    /// step, in microseconds.
    fn measure(&self) -> (f64, f64, f64) {
        for arm in [Arm::Plain, Arm::Recorded, Arm::Durable] {
            self.once(arm);
        }
        let orders = [
            [Arm::Plain, Arm::Recorded, Arm::Durable],
            [Arm::Recorded, Arm::Durable, Arm::Plain],
            [Arm::Durable, Arm::Plain, Arm::Recorded],
        ];
        let (mut plain, mut recorded, mut durable) = (Vec::new(), Vec::new(), Vec::new());
        let per_step = |d: f64| d * 1_000_000.0 / f64::from(u32::try_from(COUNT).unwrap());
        for round in 0..ROUNDS {
            let mut times = [0.0; 3];
            for arm in orders[round % orders.len()] {
                times[arm as usize] = self.once(arm).as_secs_f64();
            }
            plain.push(per_step(times[0]));
            recorded.push(per_step(times[1] - times[0]));
            durable.push(per_step(times[2] - times[0]));
        }
        (median(plain), median(recorded), median(durable))
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

#[test]
#[ignore = "measures time; run with --release -- --ignored --nocapture"]
fn the_cost_of_a_durable_step() {
    let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("durable-cost");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    for i in 0..COUNT {
        fs::write(
            dir.join(format!("data/f{i}.txt")),
            format!("{i:04}{}", "y".repeat(500)),
        )
        .unwrap();
    }
    let writes = format!(
        "module bench
fn main(fs: Fs) -> Int uses {{ io.fs.write }} {{
    var i = 0
    while i < {COUNT} {{
        match fs.write(\"out/f\" ++ i ++ \".txt\", \"step \" ++ i) {{
            Ok(done) -> {{ i += 1 }},
            Err(why) -> {{ i += 1 }},
        }}
    }}
    i
}}"
    );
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
    println!("| {COUNT} steps | plain, per step | recorded, + per step | durable, + per step |");
    println!("|---|---|---|---|");
    for (name, src, grants) in [
        ("writes (acts)", writes, vec!["fs.write=out".to_string()]),
        (
            "reads (observations)",
            reads,
            vec!["fs.read=data".to_string()],
        ),
    ] {
        let parsed = parse(&src);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        let bench = Bench {
            module: &parsed.module,
            src: &src,
            dir: &dir,
            grants,
        };
        let (plain, recorded, durable) = bench.measure();
        println!("| {name} | {plain:.1} µs | {recorded:.1} µs | {durable:.1} µs |");
    }
}

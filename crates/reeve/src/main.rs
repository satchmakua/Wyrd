//! `reeve` binary entry point — a thin wrapper over [`reeve`].

use std::process::ExitCode;

use clap::Parser;
use reeve::{run, Cli};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok((output, code)) => {
            if !output.is_empty() {
                println!("{output}");
            }
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        Err(err) => {
            // Errors go to stderr so `--json` stdout stays machine-parseable.
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

use std::io::{self, Write};
use std::process::ExitCode;

use clap::Parser;
use zemeal::cli::{Cli, run};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let mut stderr = io::stderr().lock();
            let _write_result = writeln!(stderr, "error: {err}");
            ExitCode::FAILURE
        }
    }
}

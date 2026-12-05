use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use payments_engine::error::AppError;
use payments_engine::output::write_accounts;
use payments_engine::runner::process_stream;

/// Toy payments engine: reads transactions from a CSV file and prints the
/// final client balances as CSV on stdout.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// CSV file with the transactions to process
    input: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(&cli.input) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &Path) -> Result<(), AppError> {
    let input = BufReader::new(File::open(path)?);
    let (engine, report) = process_stream(input, &mut io::stderr().lock())?;

    write_accounts(BufWriter::new(io::stdout().lock()), engine.accounts())?;

    eprintln!(
        "processed {} rows, skipped {}",
        report.processed, report.skipped
    );
    Ok(())
}

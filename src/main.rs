use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    run(&cli.input)
}

fn run(path: &Path) -> Result<()> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let input = BufReader::new(file);
    let (engine, report) = process_stream(input, &mut io::stderr().lock())?;

    write_accounts(BufWriter::new(io::stdout().lock()), engine.accounts())?;

    eprintln!(
        "processed {} rows, skipped {}",
        report.processed, report.skipped
    );
    Ok(())
}

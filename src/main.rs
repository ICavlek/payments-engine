use std::env;
use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::process::ExitCode;

use payments_engine::error::AppError;
use payments_engine::output::write_accounts;
use payments_engine::runner::process_stream;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        eprintln!("usage: payments-engine <transactions.csv>");
        return ExitCode::from(2);
    };

    match run(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &str) -> Result<(), AppError> {
    let input = BufReader::new(File::open(path)?);
    let (engine, report) = process_stream(input, &mut io::stderr().lock())?;

    write_accounts(BufWriter::new(io::stdout().lock()), engine.accounts())?;

    eprintln!(
        "processed {} rows, skipped {}",
        report.processed, report.skipped
    );
    Ok(())
}

use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;

use anyhow::{Context, Result};
use payments_engine::config::Config;
use payments_engine::output::write_accounts;
use payments_engine::pipeline::process_stream;
use tracing::info;

use crate::cli::Cli;
use crate::telemetry;

/// Starts up and processes the file named on the command line.
pub fn run(cli: &Cli) -> Result<()> {
    let config = cli.config_or_exit();
    telemetry::init();
    info!(?config, "configuration");
    process_file(&cli.input, &config)
}

fn process_file(path: &Path, config: &Config) -> Result<()> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let input = BufReader::new(file);
    let (engine, report) = process_stream(input, config)?;

    write_accounts(io::stdout(), engine.accounts())?;

    info!(
        processed = report.processed,
        skipped = report.skipped,
        "finished"
    );
    Ok(())
}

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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(config.worker_threads)
        .build()
        .context("failed to start the runtime")?;
    let outcome = runtime.block_on(process_stream(input, config))?;

    write_accounts(
        io::stdout(),
        outcome
            .accounts
            .iter()
            .map(|(client, account)| (*client, account)),
    )?;

    info!(
        processed = outcome.report.processed,
        skipped = outcome.report.skipped,
        "finished"
    );
    Ok(())
}

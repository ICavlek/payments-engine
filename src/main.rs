use std::fs::File;
use std::io::{self, BufReader, IsTerminal};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use payments_engine::config::{Config, ConfigOverrides};
use payments_engine::output::write_accounts;
use payments_engine::runner::process_stream;
use tracing::info;
use tracing_subscriber::EnvFilter;

/// Toy payments engine: reads transactions from a CSV file and prints the
/// final client balances as CSV on stdout.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// CSV file with the transactions to process
    input: PathBuf,

    /// TOML file with settings. Flags and environment variables win over it;
    /// without this option no file is read
    #[arg(long, env = "PAYMENTS_CONFIG")]
    config: Option<PathBuf>,

    #[command(flatten)]
    settings: ConfigOverrides,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = load_config(&cli).unwrap_or_else(|error| {
        Cli::command()
            .error(ErrorKind::ValueValidation, error)
            .exit()
    });
    init_tracing();
    info!(?config, "configuration");
    run(&cli.input, &config)
}

/// Builds the configuration: defaults, then the file if one was named, then
/// environment variables, then flags.
fn load_config(cli: &Cli) -> Result<Config, Box<dyn std::error::Error>> {
    let file = match &cli.config {
        Some(path) => ConfigOverrides::from_file(path)?,
        None => ConfigOverrides::default(),
    };
    Ok(Config::from_overrides(&cli.settings.clone().over(file))?)
}

/// Logs go to stderr so that stdout carries only the CSV output. Verbosity
/// follows `RUST_LOG` and defaults to `info`, which includes all warnings.
fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .init();
}

fn run(path: &Path, config: &Config) -> Result<()> {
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

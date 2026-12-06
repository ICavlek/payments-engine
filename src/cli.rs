use std::path::PathBuf;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use payments_engine::config::{Config, ConfigOverrides};

/// Toy payments engine: reads transactions from a CSV file and prints the
/// final client balances as CSV on stdout.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    /// CSV file with the transactions to process
    pub input: PathBuf,

    /// TOML file with settings. Flags and environment variables win over it;
    /// without this option no file is read
    #[arg(long, env = "PAYMENTS_CONFIG")]
    pub config: Option<PathBuf>,

    #[command(flatten)]
    pub settings: ConfigOverrides,
}

impl Cli {
    /// The validated configuration, or a usage error (exit code 2) that names
    /// the problem. Nothing falls back to a default silently.
    pub fn config_or_exit(&self) -> Config {
        self.load_config().unwrap_or_else(|error| {
            Cli::command()
                .error(ErrorKind::ValueValidation, error)
                .exit()
        })
    }

    /// Builds the configuration: defaults, then the file if one was named,
    /// then environment variables, then flags.
    fn load_config(&self) -> Result<Config, Box<dyn std::error::Error>> {
        let file = match &self.config {
            Some(path) => ConfigOverrides::from_file(path)?,
            None => ConfigOverrides::default(),
        };
        Ok(Config::from_overrides(&self.settings.clone().over(file))?)
    }
}

mod app;
mod cli;
mod telemetry;

use anyhow::Result;
use clap::Parser;

fn main() -> Result<()> {
    app::run(&cli::Cli::parse())
}

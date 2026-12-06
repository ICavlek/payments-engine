use std::io::{self, IsTerminal};

use tracing_subscriber::EnvFilter;

/// Logs go to stderr so that stdout carries only the CSV output. Verbosity
/// follows `RUST_LOG` and defaults to `info`, which includes all warnings.
pub fn init() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .init();
}

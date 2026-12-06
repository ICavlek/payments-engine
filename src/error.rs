use thiserror::Error;

use crate::domain::AccountError;
use crate::engine::EngineError;
use crate::input::IdError;

/// Failures that stop a whole run, as opposed to per-row problems, which are
/// reported as warnings and skipped.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),
    #[error(
        "missing or unexpected header: the first line must name the columns type, client, tx and amount"
    )]
    InvalidHeader,
    #[error(transparent)]
    Account(#[from] AccountError),
    #[error(transparent)]
    Ids(#[from] IdError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("a shard stopped before the whole input was read")]
    WorkerStopped,
    #[error("a shard failed")]
    WorkerFailed,
}

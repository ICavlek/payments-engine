use thiserror::Error;

use crate::account::AccountError;

/// Failures that stop a whole run, as opposed to per-row problems, which are
/// reported as warnings and skipped.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),
    #[error(transparent)]
    Account(#[from] AccountError),
}

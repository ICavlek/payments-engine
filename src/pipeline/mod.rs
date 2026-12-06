use std::io::Read;

use tracing::warn;

use crate::config::Config;
use crate::engine::Engine;
use crate::error::AppError;
use crate::input::{IdError, IdRegistry, read_transactions};

#[cfg(test)]
mod capture;
mod report;
mod shard;

pub use report::{Report, apply};
pub use shard::{Batch, Item, run_shard, shard_of};

/// Streams CSV rows through a fresh engine. Every row that cannot be parsed,
/// reuses a transaction ID or is rejected by the engine is logged as a warning
/// and counted, never dropped silently. Running out of room for transaction
/// IDs is different: it affects every later row, so it stops the run.
pub fn process_stream<R: Read>(input: R, config: &Config) -> Result<(Engine, Report), AppError> {
    let deposits = config.preallocate_maps_size / config.shards as u64;
    let mut engine =
        Engine::with_capacity(deposits as usize, config.preallocate_accounts as usize)?;
    let mut ids = IdRegistry::from_config(config)?;
    let mut report = Report::default();

    for (index, row) in read_transactions(input)?.enumerate() {
        let record = index as u64 + 1;
        match row {
            Ok(transaction) => {
                if transaction.kind.takes_amount() {
                    match ids.admit(transaction.tx) {
                        Ok(()) => {}
                        Err(IdError::Duplicate) => {
                            report.skipped += 1;
                            warn!(
                                record,
                                client = transaction.client,
                                tx = transaction.tx,
                                error = %IdError::Duplicate,
                                "transaction rejected"
                            );
                            continue;
                        }
                        Err(fatal) => return Err(fatal.into()),
                    }
                }
                apply(&mut engine, &mut report, record, transaction);
            }
            Err(error) => {
                report.skipped += 1;
                warn!(record, %error, "row could not be parsed");
            }
        }
    }
    Ok((engine, report))
}

#[cfg(test)]
mod tests;

use std::io::Read;

use tokio::sync::mpsc;
use tracing::warn;

use crate::config::Config;
use crate::domain::{Account, ClientId, Transaction};
use crate::engine::Engine;
use crate::error::AppError;
use crate::input::{IdError, IdRegistry, read_transactions};

mod report;
mod route;
mod shard;

pub use report::{Report, apply};
pub use route::route;
pub use shard::{Item, run_shard, shard_of};

/// What a run produces: every account, sorted by client, and the counts.
#[derive(Debug)]
pub struct Outcome {
    pub accounts: Vec<(ClientId, Account)>,
    pub report: Report,
}

/// Runs the sharded pipeline. One engine per shard, each in its own task with
/// its own bounded channel, and a reader that sends every row to the shard
/// that owns its client. When the input ends the channels close, each shard
/// hands back its engine, and the accounts are merged.
///
/// Every row that cannot be parsed, reuses a transaction ID or is rejected by
/// an engine is logged as a warning and counted, never dropped silently.
/// Running out of room for transaction IDs, a missing header or a failed shard
/// affects the whole run, so it stops with an error and no accounts.
pub async fn process_stream<R: Read>(input: R, config: &Config) -> Result<Outcome, AppError> {
    let deposits = (config.preallocate_maps_size / config.shards as u64) as usize;
    let accounts = config.preallocate_accounts as usize;
    let capacity = config.channel_capacity * config.batch_size;

    let mut senders = Vec::with_capacity(config.shards);
    let mut shards = Vec::with_capacity(config.shards);
    for _ in 0..config.shards {
        let engine = Engine::with_capacity(deposits, accounts)?;
        let (sender, receiver) = mpsc::channel(capacity);
        senders.push(sender);
        shards.push(tokio::spawn(run_shard(receiver, engine, config.batch_size)));
    }

    let routed = route(input, &senders, config).await;
    drop(senders);
    let reader_report = match routed {
        Ok(report) => report,
        Err(error) => {
            for shard in &shards {
                shard.abort();
            }
            return Err(match error {
                AppError::WorkerStopped => AppError::WorkerFailed,
                other => other,
            });
        }
    };

    let mut report = reader_report;
    let mut accounts = Vec::new();
    for shard in shards {
        let (engine, shard_report) = shard.await.map_err(|_| AppError::WorkerFailed)?;
        report += shard_report;
        accounts.extend(engine.into_accounts());
    }
    accounts.sort_by_key(|&(client, _)| client);
    Ok(Outcome { accounts, report })
}

/// Streams CSV rows through one engine, in order, with no channels or tasks.
/// It is the reference the sharded pipeline is checked against. Every row that
/// cannot be parsed, reuses a transaction ID or is rejected by the engine is
/// logged as a warning and counted, never dropped silently. Running out of
/// room for transaction IDs is different: it affects every later row, so it
/// stops the run.
pub fn process_sequential<R: Read>(
    input: R,
    config: &Config,
) -> Result<(Engine, Report), AppError> {
    let deposits = config.preallocate_maps_size / config.shards as u64;
    let mut engine =
        Engine::with_capacity(deposits as usize, config.preallocate_accounts as usize)?;
    let mut ids = IdRegistry::from_config(config)?;
    let mut report = Report::default();

    for (index, row) in read_transactions(input)?.enumerate() {
        let record = index as u64 + 1;
        match row {
            Ok(transaction) => {
                if admit(&mut ids, &mut report, record, &transaction)? {
                    apply(&mut engine, &mut report, record, transaction);
                }
            }
            Err(error) => {
                report.skipped += 1;
                warn!(record, %error, "row could not be parsed");
            }
        }
    }
    Ok((engine, report))
}

/// Whether a row goes on to an engine. A repeated transaction ID is warned
/// about and dropped. Running out of room for IDs stops the whole run.
fn admit(
    ids: &mut IdRegistry,
    report: &mut Report,
    record: u64,
    transaction: &Transaction,
) -> Result<bool, AppError> {
    if !transaction.kind.takes_amount() {
        return Ok(true);
    }
    match ids.admit(transaction.tx) {
        Ok(()) => Ok(true),
        Err(IdError::Duplicate) => {
            report.skipped += 1;
            warn!(
                record,
                client = transaction.client,
                tx = transaction.tx,
                error = %IdError::Duplicate,
                "transaction rejected"
            );
            Ok(false)
        }
        Err(fatal) => Err(fatal.into()),
    }
}

#[cfg(test)]
mod tests;

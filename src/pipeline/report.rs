use std::ops::AddAssign;

use tracing::warn;

use crate::domain::Transaction;
use crate::engine::Engine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    pub processed: u64,
    pub skipped: u64,
}

impl AddAssign for Report {
    fn add_assign(&mut self, other: Report) {
        self.processed += other.processed;
        self.skipped += other.skipped;
    }
}

/// Applies one row to an engine and counts it. A row the engine rejects is
/// logged as a warning with its record number, client and transaction, and
/// counted as skipped, never dropped silently.
pub fn apply(engine: &mut Engine, report: &mut Report, record: u64, transaction: Transaction) {
    let (client, tx) = (transaction.client, transaction.tx);
    if let Some(amount) = transaction.amount
        && !transaction.kind.takes_amount()
    {
        warn!(
            record,
            client,
            tx,
            %amount,
            "ignoring amount on a row that refers to an earlier transaction"
        );
    }
    match engine.process(transaction) {
        Ok(()) => report.processed += 1,
        Err(error) => {
            report.skipped += 1;
            warn!(record, client, tx, %error, "transaction rejected");
        }
    }
}

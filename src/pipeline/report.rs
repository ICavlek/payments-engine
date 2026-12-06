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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::TransactionKind;
    use crate::pipeline::capture::capture;

    fn transaction(
        kind: TransactionKind,
        client: u16,
        tx: u32,
        amount: Option<&str>,
    ) -> Transaction {
        Transaction {
            kind,
            client,
            tx,
            amount: amount.map(|value| value.parse().unwrap()),
        }
    }

    fn apply_rows(rows: Vec<Transaction>) -> (Engine, Report, String) {
        let ((engine, report), logs) = capture(|| {
            let mut engine = Engine::new();
            let mut report = Report::default();
            for (index, row) in rows.into_iter().enumerate() {
                apply(&mut engine, &mut report, index as u64 + 1, row);
            }
            (engine, report)
        });
        (engine, report, logs)
    }

    #[test]
    fn apply_counts_an_applied_row_and_a_rejected_one() {
        let (engine, report, logs) = apply_rows(vec![
            transaction(TransactionKind::Deposit, 1, 1, Some("1.0")),
            transaction(TransactionKind::Withdrawal, 1, 2, Some("5.0")),
        ]);

        assert_eq!(
            report,
            Report {
                processed: 1,
                skipped: 1
            }
        );
        assert_eq!(engine.accounts().count(), 1);
        assert!(logs.contains("record=2 client=1 tx=2"));
        assert!(logs.contains("insufficient available funds"));
    }

    #[test]
    fn apply_warns_about_an_amount_on_a_dispute_row() {
        let (_, report, logs) = apply_rows(vec![
            transaction(TransactionKind::Deposit, 1, 1, Some("10.0")),
            transaction(TransactionKind::Dispute, 1, 1, Some("99.0")),
        ]);

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 0
            }
        );
        assert!(logs.contains("record=2 client=1 tx=1 amount=99.0000"));
    }

    #[test]
    fn reports_add_up() {
        let mut total = Report {
            processed: 3,
            skipped: 1,
        };

        total += Report {
            processed: 4,
            skipped: 2,
        };

        assert_eq!(
            total,
            Report {
                processed: 7,
                skipped: 3
            }
        );
    }
}

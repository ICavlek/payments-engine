use std::io::Read;
use std::ops::AddAssign;

use tracing::warn;

use crate::config::Config;
use crate::domain::Transaction;
use crate::engine::Engine;
use crate::error::AppError;
use crate::input::{IdError, IdRegistry, read_transactions};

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

/// Streams CSV rows through a fresh engine. Every row that cannot be parsed,
/// reuses a transaction ID or is rejected by the engine is logged as a warning
/// and counted, never dropped silently. Running out of room for transaction
/// IDs is different: it affects every later row, so it stops the run.
pub fn process_stream<R: Read>(input: R, config: &Config) -> Result<(Engine, Report), AppError> {
    let mut engine = Engine::new();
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
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use tracing_subscriber::fmt::MakeWriter;

    use super::*;
    use crate::domain::TransactionKind;

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Captured {
        type Writer = Captured;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// A small configuration, so tests do not reserve the default memory.
    fn small(limit: u64) -> Config {
        Config {
            max_tracked_transactions: limit,
            preallocate_tracked_transactions: 0,
            preallocate_maps_size: 0,
            ..Config::default()
        }
    }

    fn run(input: &str) -> (Engine, Report, String) {
        let (outcome, logs) = run_with(input, &small(1_000));
        let (engine, report) = outcome.unwrap();
        (engine, report, logs)
    }

    fn run_with(input: &str, config: &Config) -> (Result<(Engine, Report), AppError>, String) {
        let captured = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(captured.clone())
            .with_ansi(false)
            .without_time()
            .finish();
        let outcome = tracing::subscriber::with_default(subscriber, || {
            process_stream(input.as_bytes(), config)
        });
        let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        (outcome, logs)
    }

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
        let captured = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(captured.clone())
            .with_ansi(false)
            .without_time()
            .finish();
        let mut engine = Engine::new();
        let mut report = Report::default();
        tracing::subscriber::with_default(subscriber, || {
            for (index, row) in rows.into_iter().enumerate() {
                apply(&mut engine, &mut report, index as u64 + 1, row);
            }
        });
        let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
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

    #[test]
    fn counts_processed_rows_without_warnings() {
        let (engine, report, logs) =
            run("type,client,tx,amount\ndeposit,1,1,1.0\ndeposit,2,2,2.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 0
            }
        );
        assert_eq!(engine.accounts().count(), 2);
        assert!(logs.is_empty());
    }

    #[test]
    fn fails_instead_of_losing_the_first_row_when_the_header_is_missing() {
        let result = process_stream("deposit,1,1,1.0\n".as_bytes(), &small(10));

        assert!(matches!(result, Err(AppError::InvalidHeader)));
    }

    fn available(engine: &Engine, client: u16) -> String {
        let (_, account) = engine
            .accounts()
            .find(|&(id, _)| id == client)
            .expect("account exists");
        account.available().to_string()
    }

    #[test]
    fn a_repeated_withdrawal_is_rejected_and_not_debited_twice() {
        let (engine, report, logs) = run("type,client,tx,amount\n\
             deposit,1,1,10.0\n\
             withdrawal,1,2,4.0\n\
             withdrawal,1,2,4.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 1
            }
        );
        assert_eq!(available(&engine, 1), "6.0000");
        assert!(logs.contains("record=3 client=1 tx=2"));
        assert!(logs.contains("transaction id is already in use"));
    }

    #[test]
    fn an_id_cannot_be_reused_across_deposits_and_withdrawals() {
        let (engine, report, _) = run("type,client,tx,amount\n\
             deposit,1,1,10.0\n\
             withdrawal,1,1,1.0\n\
             withdrawal,1,2,4.0\n\
             deposit,2,2,1.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 2
            }
        );
        assert_eq!(available(&engine, 1), "6.0000");
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn a_rejected_row_still_uses_up_its_id() {
        let (engine, report, _) = run("type,client,tx,amount\n\
             deposit,1,1,1.0\n\
             withdrawal,1,2,5.0\n\
             deposit,1,3,10.0\n\
             withdrawal,1,2,5.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 2
            }
        );
        assert_eq!(available(&engine, 1), "11.0000");
    }

    #[test]
    fn a_zero_amount_row_uses_up_its_id_too() {
        let (engine, report, _) = run("type,client,tx,amount\n\
             deposit,1,1,0.0\n\
             deposit,1,1,5.0\n");

        assert_eq!(
            report,
            Report {
                processed: 0,
                skipped: 2
            }
        );
        assert_eq!(engine.accounts().count(), 0);
    }

    #[test]
    fn the_id_of_a_charged_back_deposit_cannot_be_reused_by_another_client() {
        let (engine, report, _) = run("type,client,tx,amount\n\
             deposit,1,1,10.0\n\
             dispute,1,1\n\
             chargeback,1,1\n\
             deposit,2,1,1.0\n");

        assert_eq!(
            report,
            Report {
                processed: 3,
                skipped: 1
            }
        );
        assert_eq!(engine.accounts().count(), 1);
    }

    fn rows(count: u32) -> String {
        let mut input = String::from("type,client,tx,amount\n");
        for tx in 1..=count {
            input.push_str(&format!("deposit,1,{tx},1.0\n"));
        }
        input
    }

    #[test]
    fn running_out_of_room_for_ids_stops_the_run_with_no_result() {
        let (outcome, _) = run_with(&rows(4), &small(3));

        assert!(matches!(
            outcome,
            Err(AppError::Ids(IdError::CapacityExceeded { limit: 3 }))
        ));
    }

    #[test]
    fn a_run_that_exactly_fits_the_limit_succeeds() {
        let (outcome, logs) = run_with(&rows(3), &small(3));

        let (_, report) = outcome.unwrap();
        assert_eq!(
            report,
            Report {
                processed: 3,
                skipped: 0
            }
        );
        assert!(logs.contains("95%"));
    }

    #[test]
    fn repeated_ids_do_not_count_against_the_limit() {
        let input = "type,client,tx,amount\n\
             deposit,1,1,1.0\n\
             deposit,1,1,1.0\n\
             deposit,1,1,1.0\n\
             deposit,1,2,1.0\n";

        let (outcome, _) = run_with(input, &small(2));

        let (_, report) = outcome.unwrap();
        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 2
            }
        );
    }

    #[test]
    fn warns_once_at_the_warning_level_and_once_at_95_percent() {
        let (outcome, logs) = run_with(&rows(10), &small(10));

        assert!(outcome.is_ok());
        assert_eq!(logs.matches("reached the warning level").count(), 1);
        assert_eq!(logs.matches("reached 95% of the limit").count(), 1);
        assert!(logs.contains("WARN"));
        assert!(logs.contains("ERROR"));
        assert!(logs.contains("tracked=8 limit=10 percent=80"));
        assert!(logs.contains("tracked=9 limit=10 percent=95"));
    }

    #[test]
    fn stays_quiet_below_the_warning_level() {
        let (outcome, logs) = run_with(&rows(7), &small(10));

        assert!(outcome.is_ok());
        assert!(!logs.contains("reached"));
    }

    #[test]
    fn memory_that_cannot_be_reserved_fails_before_any_row_is_read() {
        let config = Config {
            max_tracked_transactions: u64::MAX,
            preallocate_tracked_transactions: u64::MAX,
            ..Config::default()
        };

        let (outcome, _) = run_with(&rows(1), &config);

        assert!(matches!(
            outcome,
            Err(AppError::Ids(IdError::CannotReserve { .. }))
        ));
    }

    #[test]
    fn dispute_style_rows_do_not_use_up_ids() {
        let (_, report, _) = run("type,client,tx,amount\n\
             deposit,1,1,10.0\n\
             dispute,1,1\n\
             resolve,1,1\n\
             dispute,1,1\n");

        assert_eq!(
            report,
            Report {
                processed: 4,
                skipped: 0
            }
        );
    }

    #[test]
    fn warns_about_an_amount_on_a_dispute_row_but_still_applies_it() {
        let (engine, report, logs) = run("type,client,tx,amount\n\
             deposit,1,1,10.0\n\
             dispute,1,1,99.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 0
            }
        );
        assert!(logs.contains("ignoring amount"));
        assert!(logs.contains("record=2 client=1 tx=1 amount=99.0000"));
        let (_, account) = engine.accounts().next().unwrap();
        assert_eq!(account.held().to_string(), "10.0000");
    }

    #[test]
    fn warns_about_unparsable_and_rejected_rows_and_continues() {
        let (engine, report, logs) = run("type,client,tx,amount\n\
             bogus,1,1,1.0\n\
             withdrawal,1,2,5.0\n\
             deposit,1,3,1.0\n");

        assert_eq!(
            report,
            Report {
                processed: 1,
                skipped: 2
            }
        );
        assert_eq!(engine.accounts().count(), 1);
        assert!(logs.contains("WARN"));
        assert!(logs.contains("row could not be parsed record=1"));
        assert!(logs.contains("transaction rejected record=2 client=1 tx=2"));
        assert!(logs.contains("client has no account"));
        assert!(!logs.contains("record=3"));
    }
}

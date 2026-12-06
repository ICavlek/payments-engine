use std::io::Read;

use tracing::warn;

use crate::engine::Engine;
use crate::error::AppError;
use crate::ids::IdRegistry;
use crate::transaction::read_transactions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    pub processed: u64,
    pub skipped: u64,
}

/// Streams CSV rows through a fresh engine. Every row that cannot be parsed,
/// reuses a transaction ID or is rejected by the engine is logged as a warning
/// and counted, never dropped silently.
pub fn process_stream<R: Read>(input: R) -> Result<(Engine, Report), AppError> {
    let mut engine = Engine::new();
    let mut ids = IdRegistry::new();
    let mut report = Report::default();

    for (index, row) in read_transactions(input)?.enumerate() {
        let record = index + 1;
        match row {
            Ok(transaction) => {
                let (client, tx) = (transaction.client, transaction.tx);
                if let Some(amount) = transaction.amount
                    && !transaction.kind.takes_amount()
                {
                    warn!(record, client, tx, %amount, "ignoring amount on a row that refers to an earlier transaction");
                }
                if transaction.kind.takes_amount()
                    && let Err(error) = ids.admit(tx)
                {
                    report.skipped += 1;
                    warn!(record, client, tx, %error, "transaction rejected");
                    continue;
                }
                match engine.process(transaction) {
                    Ok(()) => report.processed += 1,
                    Err(error) => {
                        report.skipped += 1;
                        warn!(record, client, tx, %error, "transaction rejected");
                    }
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

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use tracing_subscriber::fmt::MakeWriter;

    use super::*;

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

    fn run(input: &str) -> (Engine, Report, String) {
        let captured = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(captured.clone())
            .with_ansi(false)
            .without_time()
            .finish();
        let (engine, report) = tracing::subscriber::with_default(subscriber, || {
            process_stream(input.as_bytes()).unwrap()
        });
        let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        (engine, report, logs)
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
        let result = process_stream("deposit,1,1,1.0\n".as_bytes());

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

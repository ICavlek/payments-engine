use std::io::Write;
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;

use super::*;
use crate::domain::{Account, Transaction, TransactionKind};
use crate::engine::EngineError;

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

/// Returns what `work` returns and everything it logged, without colours or
/// timestamps.
fn capture<T>(work: impl FnOnce() -> T) -> (T, String) {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_ansi(false)
        .without_time()
        .finish();
    let result = tracing::subscriber::with_default(subscriber, work);
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    (result, logs)
}

/// A small configuration, so tests do not reserve the default memory.
fn small(limit: u64) -> Config {
    Config {
        max_tracked_transactions: limit,
        preallocate_tracked_transactions: 0,
        preallocate_maps_size: 0,
        preallocate_accounts: 0,
        ..Config::default()
    }
}

fn run(input: &str) -> (Engine, Report, String) {
    let (outcome, logs) = run_with(input, &small(1_000));
    let (engine, report) = outcome.unwrap();
    (engine, report, logs)
}

fn run_with(input: &str, config: &Config) -> (Result<(Engine, Report), AppError>, String) {
    capture(|| process_sequential(input.as_bytes(), config))
}

#[test]
fn counts_processed_rows_without_warnings() {
    let (engine, report, logs) = run("type,client,tx,amount\ndeposit,1,1,1.0\ndeposit,2,2,2.0\n");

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
    let result = process_sequential("deposit,1,1,1.0\n".as_bytes(), &small(10));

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
fn engine_memory_that_cannot_be_reserved_fails_before_any_row_is_read() {
    let config = Config {
        shards: 1,
        preallocate_maps_size: u64::MAX,
        ..small(1_000)
    };

    let (outcome, _) = run_with(&rows(1), &config);

    assert!(matches!(
        outcome,
        Err(AppError::Engine(EngineError::CannotReserve {
            what: "deposit records",
            ..
        }))
    ));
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

fn transaction(kind: TransactionKind, client: u16, tx: u32, amount: Option<&str>) -> Transaction {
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

fn sequential_accounts(input: &str) -> (Vec<(u16, Account)>, Report) {
    let (engine, report) = process_sequential(input.as_bytes(), &small(1_000)).unwrap();
    let mut accounts: Vec<_> = engine.into_accounts().collect();
    accounts.sort_by_key(|&(client, _)| client);
    (accounts, report)
}

fn sharded_config(shards: usize, batch_size: usize) -> Config {
    Config {
        shards,
        batch_size,
        channel_capacity: 2,
        ..small(1_000)
    }
}

const MIXED: &str = "type,client,tx,amount\n\
    deposit,1,1,10.0\n\
    deposit,2,2,20.0\n\
    deposit,3,3,30.0\n\
    withdrawal,1,4,4.0\n\
    dispute,2,2\n\
    dispute,3,3\n\
    resolve,3,3\n\
    chargeback,2,2\n\
    deposit,2,5,1.0\n\
    dispute,1,1\n\
    dispute,2,3\n\
    withdrawal,9,6,1.0\n\
    deposit,4,7,0.0\n\
    deposit,3,3,5.0\n\
    bogus,1,8,1.0\n\
    deposit,5,9,2.5\n\
    withdrawal,5,10,100.0\n";

#[tokio::test]
async fn the_sharded_run_gives_the_same_accounts_and_counts_as_the_plain_loop() {
    let (expected_accounts, expected_report) = sequential_accounts(MIXED);

    for shards in [1, 2, 3, 4, 8] {
        for batch_size in [1, 2, 100] {
            let outcome = process_stream(MIXED.as_bytes(), &sharded_config(shards, batch_size))
                .await
                .unwrap();

            assert_eq!(
                outcome.accounts, expected_accounts,
                "{shards} shards, batch {batch_size}"
            );
            assert_eq!(
                outcome.report, expected_report,
                "{shards} shards, batch {batch_size}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sharded_run_matches_on_several_threads_too() {
    let (expected_accounts, expected_report) = sequential_accounts(MIXED);

    let outcome = process_stream(MIXED.as_bytes(), &sharded_config(4, 2))
        .await
        .unwrap();

    assert_eq!(outcome.accounts, expected_accounts);
    assert_eq!(outcome.report, expected_report);
}

#[tokio::test]
async fn the_accounts_come_back_sorted_by_client() {
    let outcome = process_stream(MIXED.as_bytes(), &sharded_config(4, 2))
        .await
        .unwrap();

    let clients: Vec<u16> = outcome.accounts.iter().map(|&(client, _)| client).collect();
    let mut sorted = clients.clone();
    sorted.sort();
    assert_eq!(clients, sorted);
}

#[tokio::test]
async fn an_empty_input_gives_no_accounts() {
    let outcome = process_stream("type,client,tx,amount\n".as_bytes(), &sharded_config(4, 2))
        .await
        .unwrap();

    assert!(outcome.accounts.is_empty());
    assert_eq!(outcome.report, Report::default());
}

#[tokio::test]
async fn a_missing_header_fails_the_sharded_run() {
    let outcome = process_stream("deposit,1,1,1.0\n".as_bytes(), &sharded_config(4, 2)).await;

    assert!(matches!(outcome, Err(AppError::InvalidHeader)));
}

#[tokio::test]
async fn running_out_of_room_for_ids_fails_the_sharded_run_with_no_accounts() {
    let config = Config {
        max_tracked_transactions: 2,
        ..sharded_config(4, 2)
    };

    let outcome = process_stream(MIXED.as_bytes(), &config).await;

    assert!(matches!(
        outcome,
        Err(AppError::Ids(IdError::CapacityExceeded { limit: 2 }))
    ));
}

#[tokio::test]
async fn engine_memory_that_cannot_be_reserved_fails_the_sharded_run_at_startup() {
    let config = Config {
        shards: 1,
        preallocate_maps_size: u64::MAX,
        ..sharded_config(1, 2)
    };

    let outcome = process_stream(MIXED.as_bytes(), &config).await;

    assert!(matches!(
        outcome,
        Err(AppError::Engine(EngineError::CannotReserve { .. }))
    ));
}

use tokio::sync::mpsc;

use crate::domain::{ClientId, Transaction};
use crate::engine::Engine;

use super::{Report, apply};

/// A parsed row with its record number, so a worker can name it in a warning
/// even though it only sees part of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub record: u64,
    pub transaction: Transaction,
}

const GOLDEN_RATIO: u64 = 0x9E37_79B9_7F4A_7C15;

/// The shard that owns a client. A multiplicative hash of the client ID, so
/// the same client always maps to the same shard in every run, and IDs with a
/// pattern (all even, consecutive) still spread over all shards.
pub fn shard_of(client: ClientId, shards: usize) -> usize {
    let hash = u64::from(client).wrapping_mul(GOLDEN_RATIO);
    ((hash >> 32) % shards as u64) as usize
}

/// Applies the rows that arrive on `rx`, one at a time and in the order they
/// arrive, until the channel closes. It takes up to `batch_size` waiting rows
/// per wake-up into one vector that it reuses for the whole run, and never
/// waits for a batch to fill. Returns the engine and the counts.
pub async fn run_shard(
    mut rx: mpsc::Receiver<Item>,
    mut engine: Engine,
    batch_size: usize,
) -> (Engine, Report) {
    let mut report = Report::default();
    let mut batch: Vec<Item> = Vec::with_capacity(batch_size);
    while rx.recv_many(&mut batch, batch_size).await > 0 {
        for Item {
            record,
            transaction,
        } in batch.drain(..)
        {
            apply(&mut engine, &mut report, record, transaction);
        }
    }
    (engine, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::TransactionKind;

    fn item(
        record: u64,
        kind: TransactionKind,
        client: u16,
        tx: u32,
        amount: Option<&str>,
    ) -> Item {
        Item {
            record,
            transaction: Transaction {
                kind,
                client,
                tx,
                amount: amount.map(|value| value.parse().unwrap()),
            },
        }
    }

    async fn run(items: Vec<Item>, batch_size: usize) -> (Engine, Report) {
        let (tx, rx) = mpsc::channel(items.len().max(1));
        for item in items {
            tx.send(item).await.unwrap();
        }
        drop(tx);
        run_shard(rx, Engine::new(), batch_size).await
    }

    #[test]
    fn a_client_always_maps_to_the_same_shard() {
        for client in [0, 1, 7, 65_535] {
            assert_eq!(shard_of(client, 4), shard_of(client, 4));
        }
    }

    #[test]
    fn the_shard_is_always_in_range() {
        for shards in [1, 2, 3, 4, 8, 1_024] {
            for client in 0..=u16::MAX {
                assert!(shard_of(client, shards) < shards);
            }
        }
    }

    #[test]
    fn one_shard_owns_every_client() {
        assert!((0..=u16::MAX).all(|client| shard_of(client, 1) == 0));
    }

    #[test]
    fn clients_spread_evenly_over_the_shards() {
        let mut counts = [0usize; 4];
        for client in 0..=u16::MAX {
            counts[shard_of(client, 4)] += 1;
        }

        for count in counts {
            assert!((15_500..=17_300).contains(&count), "uneven: {counts:?}");
        }
    }

    #[test]
    fn ids_with_a_pattern_still_use_every_shard() {
        let mut used = [false; 4];
        for client in (0..=u16::MAX).step_by(2) {
            used[shard_of(client, 4)] = true;
        }

        assert_eq!(used, [true; 4]);
    }

    #[tokio::test]
    async fn applies_every_row_and_counts_them() {
        let (engine, report) = run(
            vec![
                item(1, TransactionKind::Deposit, 1, 1, Some("10.0")),
                item(2, TransactionKind::Withdrawal, 1, 2, Some("4.0")),
                item(3, TransactionKind::Withdrawal, 1, 3, Some("99.0")),
            ],
            2,
        )
        .await;

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 1
            }
        );
        let (_, account) = engine.accounts().next().unwrap();
        assert_eq!(account.available().to_string(), "6.0000");
    }

    #[tokio::test]
    async fn keeps_the_order_of_a_clients_rows_whatever_the_batch_size() {
        for batch_size in [1, 2, 3, 100] {
            let (engine, report) = run(
                vec![
                    item(1, TransactionKind::Deposit, 1, 1, Some("10.0")),
                    item(2, TransactionKind::Dispute, 1, 1, None),
                    item(3, TransactionKind::Chargeback, 1, 1, None),
                    item(4, TransactionKind::Deposit, 1, 2, Some("1.0")),
                ],
                batch_size,
            )
            .await;

            assert_eq!(
                report,
                Report {
                    processed: 3,
                    skipped: 1
                },
                "{batch_size}"
            );
            let (_, account) = engine.accounts().next().unwrap();
            assert!(account.is_locked());
            assert_eq!(account.held().to_string(), "0.0000");
        }
    }

    #[tokio::test]
    async fn applies_more_rows_than_fit_in_one_batch() {
        let items = (1..=10)
            .map(|n| item(n, TransactionKind::Deposit, 1, n as u32, Some("1.0")))
            .collect();

        let (engine, report) = run(items, 3).await;

        assert_eq!(
            report,
            Report {
                processed: 10,
                skipped: 0
            }
        );
        let (_, account) = engine.accounts().next().unwrap();
        assert_eq!(account.available().to_string(), "10.0000");
    }

    #[tokio::test]
    async fn applies_a_partial_batch_when_the_channel_closes() {
        let (engine, report) = run(
            vec![item(1, TransactionKind::Deposit, 1, 1, Some("5.0"))],
            1_000,
        )
        .await;

        assert_eq!(
            report,
            Report {
                processed: 1,
                skipped: 0
            }
        );
        assert_eq!(engine.accounts().count(), 1);
    }

    #[tokio::test]
    async fn an_input_that_closes_at_once_returns_an_empty_engine() {
        let (engine, report) = run(vec![], 4).await;

        assert_eq!(report, Report::default());
        assert_eq!(engine.accounts().count(), 0);
    }

    #[tokio::test]
    async fn hands_back_the_engine_it_was_given_with_what_it_already_held() {
        let mut engine = Engine::with_capacity(100, 10).unwrap();
        let existing = item(1, TransactionKind::Deposit, 1, 1, Some("5.0")).transaction;
        engine.process(existing).unwrap();
        let (tx, rx) = mpsc::channel::<Item>(1);
        drop(tx);

        let (engine, report) = run_shard(rx, engine, 4).await;

        assert_eq!(report, Report::default());
        assert_eq!(engine.accounts().count(), 1);
    }
}

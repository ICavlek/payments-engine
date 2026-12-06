use std::io::Read;

use tokio::sync::mpsc;
use tracing::warn;

use super::{Item, Report, admit, shard_of};
use crate::config::Config;
use crate::error::AppError;
use crate::input::{IdRegistry, read_transactions};

/// Reads the rows and sends each one to the shard that owns its client, over
/// that shard's bounded channel. If a channel is full the reader waits, so
/// memory stays bounded. Rows of one client share a channel, so they reach
/// their shard in file order. Each shard groups what it receives into batches
/// itself.
///
/// The returned report counts only what the reader itself skips: rows that
/// cannot be parsed and repeated transaction IDs.
pub async fn route<R: Read>(
    input: R,
    senders: &[mpsc::Sender<Item>],
    config: &Config,
) -> Result<Report, AppError> {
    let mut ids = IdRegistry::from_config(config)?;
    let mut report = Report::default();

    for (index, row) in read_transactions(input)?.enumerate() {
        let record = index as u64 + 1;
        match row {
            Ok(transaction) => {
                if admit(&mut ids, &mut report, record, &transaction)? {
                    let shard = shard_of(transaction.client, senders.len());
                    senders[shard]
                        .send(Item {
                            record,
                            transaction,
                        })
                        .await
                        .map_err(|_| AppError::WorkerStopped)?;
                }
            }
            Err(error) => {
                report.skipped += 1;
                warn!(record, %error, "row could not be parsed");
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::input::IdError;

    const HEADER: &str = "type,client,tx,amount\n";

    fn config() -> Config {
        Config {
            max_tracked_transactions: 1_000,
            preallocate_tracked_transactions: 0,
            preallocate_maps_size: 0,
            preallocate_accounts: 0,
            ..Config::default()
        }
    }

    fn deposits(clients: &[u16]) -> String {
        let mut input = String::from(HEADER);
        for (index, client) in clients.iter().enumerate() {
            input.push_str(&format!("deposit,{client},{},1.0\n", index + 1));
        }
        input
    }

    fn channels(shards: usize, capacity: usize) -> (Vec<mpsc::Sender<Item>>, Vec<Receiver<Item>>) {
        (0..shards).map(|_| mpsc::channel(capacity)).unzip()
    }

    fn drain(receivers: Vec<Receiver<Item>>) -> Vec<Vec<Item>> {
        receivers
            .into_iter()
            .map(|mut receiver| {
                let mut items = Vec::new();
                while let Ok(item) = receiver.try_recv() {
                    items.push(item);
                }
                items
            })
            .collect()
    }

    async fn run(input: &str, shards: usize) -> (Result<Report, AppError>, Vec<Vec<Item>>) {
        let (senders, receivers) = channels(shards, 1_000);
        let outcome = route(input.as_bytes(), &senders, &config()).await;
        drop(senders);
        (outcome, drain(receivers))
    }

    fn clients_of(items: &[Item]) -> Vec<u16> {
        items.iter().map(|item| item.transaction.client).collect()
    }

    #[tokio::test]
    async fn every_row_reaches_the_shard_that_owns_its_client() {
        let clients: Vec<u16> = (1..=40).collect();

        let (outcome, shards) = run(&deposits(&clients), 4).await;

        assert_eq!(outcome.unwrap(), Report::default());
        for (shard, items) in shards.iter().enumerate() {
            for client in clients_of(items) {
                assert_eq!(shard_of(client, 4), shard);
            }
        }
        let received: usize = shards.iter().map(Vec::len).sum();
        assert_eq!(received, 40);
    }

    #[tokio::test]
    async fn rows_keep_their_file_order_inside_each_shard() {
        let clients: Vec<u16> = (0..200).map(|n| n % 7).collect();

        let (outcome, shards) = run(&deposits(&clients), 4).await;

        outcome.unwrap();
        for items in &shards {
            let records: Vec<u64> = items.iter().map(|item| item.record).collect();
            assert!(records.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }

    #[tokio::test]
    async fn one_clients_rows_all_go_to_one_shard_in_order() {
        let (outcome, shards) = run(&deposits(&[7; 10]), 4).await;

        outcome.unwrap();
        let owner = shard_of(7, 4);
        let records: Vec<u64> = shards[owner].iter().map(|item| item.record).collect();
        assert_eq!(records, (1..=10).collect::<Vec<u64>>());
        for (shard, items) in shards.iter().enumerate() {
            if shard != owner {
                assert!(items.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn a_repeated_id_and_a_bad_row_are_counted_and_not_sent() {
        let input =
            format!("{HEADER}deposit,1,1,1.0\ndeposit,1,1,1.0\nbogus,1,2,1.0\ndeposit,2,3,1.0\n");

        let (outcome, shards) = run(&input, 4).await;

        assert_eq!(
            outcome.unwrap(),
            Report {
                processed: 0,
                skipped: 2
            }
        );
        let received: usize = shards.iter().map(Vec::len).sum();
        assert_eq!(received, 2);
    }

    #[tokio::test]
    async fn dispute_style_rows_are_sent_to_their_clients_shard() {
        let input = format!("{HEADER}deposit,9,1,5.0\ndispute,9,1\nchargeback,9,1\n");

        let (outcome, shards) = run(&input, 4).await;

        outcome.unwrap();
        assert_eq!(clients_of(&shards[shard_of(9, 4)]), vec![9, 9, 9]);
    }

    #[tokio::test]
    async fn a_missing_header_fails_before_anything_is_sent() {
        let (outcome, shards) = run("deposit,1,1,1.0\n", 4).await;

        assert!(matches!(outcome, Err(AppError::InvalidHeader)));
        assert!(shards.iter().all(Vec::is_empty));
    }

    #[tokio::test]
    async fn running_out_of_room_for_ids_stops_the_run() {
        let (senders, _receivers) = channels(4, 1_000);
        let tight = Config {
            max_tracked_transactions: 3,
            ..config()
        };

        let outcome = route(deposits(&[1, 2, 3, 4]).as_bytes(), &senders, &tight).await;

        assert!(matches!(
            outcome,
            Err(AppError::Ids(IdError::CapacityExceeded { limit: 3 }))
        ));
    }

    #[tokio::test]
    async fn a_shard_that_has_stopped_is_reported() {
        let (senders, mut receivers) = channels(1, 1);
        drop(receivers.pop());

        let outcome = route(deposits(&[1, 1, 1]).as_bytes(), &senders, &config()).await;

        assert!(matches!(outcome, Err(AppError::WorkerStopped)));
    }

    #[tokio::test]
    async fn a_full_channel_makes_the_reader_wait_and_loses_no_rows() {
        let (senders, receivers) = channels(2, 1);
        let consumers: Vec<_> = receivers
            .into_iter()
            .map(|mut receiver| {
                tokio::spawn(async move {
                    let mut rows = 0;
                    while receiver.recv().await.is_some() {
                        tokio::task::yield_now().await;
                        rows += 1;
                    }
                    rows
                })
            })
            .collect();
        let clients: Vec<u16> = (0..500).map(|n| n % 50).collect();

        let outcome = route(deposits(&clients).as_bytes(), &senders, &config()).await;
        drop(senders);

        outcome.unwrap();
        let mut received = 0;
        for consumer in consumers {
            received += consumer.await.unwrap();
        }
        assert_eq!(received, 500);
    }
}

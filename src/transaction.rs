use std::io::Read;

use serde::Deserialize;

use crate::account::ClientId;
use crate::amount::Amount;

pub type TxId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransactionKind {
    Deposit,
    Withdrawal,
    Dispute,
    Resolve,
    Chargeback,
}

impl TransactionKind {
    /// Deposits and withdrawals carry an amount; the other kinds refer to an
    /// earlier transaction by ID and do not.
    pub fn takes_amount(self) -> bool {
        matches!(self, Self::Deposit | Self::Withdrawal)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Transaction {
    #[serde(rename = "type")]
    pub kind: TransactionKind,
    pub client: ClientId,
    pub tx: TxId,
    pub amount: Option<Amount>,
}

/// Streams transactions from CSV one record at a time, so memory use does not
/// depend on the size of the input. Malformed rows are yielded as errors and
/// the caller decides what to do with them.
pub fn read_transactions<R: Read>(
    reader: R,
) -> impl Iterator<Item = Result<Transaction, csv::Error>> {
    csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(reader)
        .into_deserialize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(s: &str) -> Option<Amount> {
        Some(s.parse().unwrap())
    }

    fn read(input: &str) -> Vec<Result<Transaction, csv::Error>> {
        read_transactions(input.as_bytes()).collect()
    }

    #[test]
    fn parses_all_transaction_types_with_whitespace() {
        let input = "type, client, tx, amount\n\
                     deposit, 1, 1, 1.0\n\
                     withdrawal, 2, 2, 0.5\n\
                     dispute, 1, 1\n\
                     resolve, 1, 1\n\
                     chargeback, 1, 1\n";
        let rows: Vec<_> = read(input).into_iter().map(Result::unwrap).collect();

        let expected = [
            (TransactionKind::Deposit, 1, 1, amount("1.0")),
            (TransactionKind::Withdrawal, 2, 2, amount("0.5")),
            (TransactionKind::Dispute, 1, 1, None),
            (TransactionKind::Resolve, 1, 1, None),
            (TransactionKind::Chargeback, 1, 1, None),
        ];
        assert_eq!(rows.len(), expected.len());
        for (row, (kind, client, tx, amount)) in rows.iter().zip(expected) {
            assert_eq!(row.kind, kind);
            assert_eq!(row.client, client);
            assert_eq!(row.tx, tx);
            assert_eq!(row.amount, amount);
        }
    }

    #[test]
    fn accepts_empty_trailing_amount() {
        let rows = read("type,client,tx,amount\ndispute,1,1,\n");
        assert_eq!(rows[0].as_ref().unwrap().amount, None);
    }

    #[test]
    fn yields_error_for_bad_rows_and_keeps_going() {
        let input = "type,client,tx,amount\n\
                     bogus,1,1,1.0\n\
                     deposit,70000,2,1.0\n\
                     deposit,1,3,-1.0\n\
                     deposit,1,4,1.00001\n\
                     deposit,1,5,abc\n\
                     deposit,1,6,2.0\n";
        let rows = read(input);

        assert_eq!(rows.len(), 6);
        assert!(rows[..5].iter().all(Result::is_err));
        assert_eq!(rows[5].as_ref().unwrap().tx, 6);
    }

    #[test]
    fn only_deposits_and_withdrawals_take_an_amount() {
        assert!(TransactionKind::Deposit.takes_amount());
        assert!(TransactionKind::Withdrawal.takes_amount());
        assert!(!TransactionKind::Dispute.takes_amount());
        assert!(!TransactionKind::Resolve.takes_amount());
        assert!(!TransactionKind::Chargeback.takes_amount());
    }

    #[test]
    fn empty_input_yields_no_rows() {
        assert!(read("type,client,tx,amount\n").is_empty());
    }
}

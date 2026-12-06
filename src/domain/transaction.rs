use serde::Deserialize;

use super::{Amount, ClientId};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_deposits_and_withdrawals_take_an_amount() {
        assert!(TransactionKind::Deposit.takes_amount());
        assert!(TransactionKind::Withdrawal.takes_amount());
        assert!(!TransactionKind::Dispute.takes_amount());
        assert!(!TransactionKind::Resolve.takes_amount());
        assert!(!TransactionKind::Chargeback.takes_amount());
    }
}

use std::collections::HashMap;
use std::fmt;

use crate::account::{Account, AccountError, ClientId};
use crate::transaction::{Transaction, TransactionKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineError {
    MissingAmount,
    InsufficientFunds,
    Overflow,
    Unsupported(TransactionKind),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingAmount => f.write_str("transaction has no amount"),
            Self::InsufficientFunds => f.write_str("insufficient available funds"),
            Self::Overflow => f.write_str("balance overflow"),
            Self::Unsupported(kind) => write!(f, "{kind:?} is not supported yet"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<AccountError> for EngineError {
    fn from(error: AccountError) -> Self {
        match error {
            AccountError::InsufficientFunds => Self::InsufficientFunds,
            AccountError::Overflow => Self::Overflow,
        }
    }
}

#[derive(Debug, Default)]
pub struct Engine {
    accounts: HashMap<ClientId, Account>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn accounts(&self) -> impl Iterator<Item = (ClientId, &Account)> {
        self.accounts
            .iter()
            .map(|(&client, account)| (client, account))
    }

    pub fn process(&mut self, transaction: Transaction) -> Result<(), EngineError> {
        match transaction.kind {
            TransactionKind::Deposit => {
                let amount = transaction.amount.ok_or(EngineError::MissingAmount)?;
                self.account_mut(transaction.client).deposit(amount)?;
            }
            TransactionKind::Withdrawal => {
                let amount = transaction.amount.ok_or(EngineError::MissingAmount)?;
                self.account_mut(transaction.client).withdraw(amount)?;
            }
            kind @ (TransactionKind::Dispute
            | TransactionKind::Resolve
            | TransactionKind::Chargeback) => return Err(EngineError::Unsupported(kind)),
        }
        Ok(())
    }

    fn account_mut(&mut self, client: ClientId) -> &mut Account {
        self.accounts.entry(client).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amount::Amount;

    fn amount(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn tx(kind: TransactionKind, client: ClientId, tx: u32, value: Option<&str>) -> Transaction {
        Transaction {
            kind,
            client,
            tx,
            amount: value.map(amount),
        }
    }

    fn balance(engine: &Engine, client: ClientId) -> (Amount, Amount) {
        let (_, account) = engine
            .accounts()
            .find(|&(id, _)| id == client)
            .expect("account exists");
        (account.available(), account.total().unwrap())
    }

    #[test]
    fn deposits_and_withdrawals_update_each_client() {
        let mut engine = Engine::new();
        let rows = [
            tx(TransactionKind::Deposit, 1, 1, Some("1.0")),
            tx(TransactionKind::Deposit, 2, 2, Some("2.0")),
            tx(TransactionKind::Deposit, 1, 3, Some("2.0")),
            tx(TransactionKind::Withdrawal, 1, 4, Some("1.5")),
            tx(TransactionKind::Withdrawal, 2, 5, Some("3.0")),
        ];
        let results: Vec<_> = rows.into_iter().map(|row| engine.process(row)).collect();

        assert_eq!(results[4], Err(EngineError::InsufficientFunds));
        assert!(results[..4].iter().all(Result::is_ok));
        assert_eq!(balance(&engine, 1), (amount("1.5"), amount("1.5")));
        assert_eq!(balance(&engine, 2), (amount("2.0"), amount("2.0")));
    }

    #[test]
    fn creates_account_on_first_mention_in_any_order() {
        let mut engine = Engine::new();
        engine
            .process(tx(TransactionKind::Deposit, 9, 1, Some("1")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Deposit, 3, 2, Some("1")))
            .unwrap();
        assert_eq!(engine.accounts().count(), 2);
    }

    #[test]
    fn failed_withdrawal_changes_nothing() {
        let mut engine = Engine::new();
        engine
            .process(tx(TransactionKind::Deposit, 1, 1, Some("1")))
            .unwrap();
        let result = engine.process(tx(TransactionKind::Withdrawal, 1, 2, Some("1.0001")));

        assert_eq!(result, Err(EngineError::InsufficientFunds));
        assert_eq!(balance(&engine, 1), (amount("1"), amount("1")));
    }

    #[test]
    fn rejects_deposit_and_withdrawal_without_amount() {
        let mut engine = Engine::new();
        assert_eq!(
            engine.process(tx(TransactionKind::Deposit, 1, 1, None)),
            Err(EngineError::MissingAmount)
        );
        assert_eq!(
            engine.process(tx(TransactionKind::Withdrawal, 1, 2, None)),
            Err(EngineError::MissingAmount)
        );
    }

    #[test]
    fn reports_dispute_flow_as_unsupported() {
        let mut engine = Engine::new();
        for kind in [
            TransactionKind::Dispute,
            TransactionKind::Resolve,
            TransactionKind::Chargeback,
        ] {
            assert_eq!(
                engine.process(tx(kind, 1, 1, None)),
                Err(EngineError::Unsupported(kind))
            );
        }
    }
}

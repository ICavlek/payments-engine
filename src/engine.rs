use std::collections::HashMap;

use thiserror::Error;

use crate::account::{Account, AccountError, ClientId};
use crate::amount::Amount;
use crate::transaction::{Transaction, TransactionKind, TxId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EngineError {
    #[error("transaction has no amount")]
    MissingAmount,
    #[error("transaction id is already in use")]
    DuplicateTransaction,
    #[error("referenced transaction does not exist")]
    UnknownTransaction,
    #[error("referenced transaction belongs to another client")]
    ClientMismatch,
    #[error("transaction is already disputed")]
    AlreadyDisputed,
    #[error(transparent)]
    Account(#[from] AccountError),
    #[error("{0:?} is not supported yet")]
    Unsupported(TransactionKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepositState {
    Normal,
    Disputed,
}

/// What the engine remembers about a deposit so it can be disputed later.
#[derive(Debug, Clone, Copy)]
struct DepositRecord {
    client: ClientId,
    amount: Amount,
    state: DepositState,
}

#[derive(Debug, Default)]
pub struct Engine {
    accounts: HashMap<ClientId, Account>,
    deposits: HashMap<TxId, DepositRecord>,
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
            TransactionKind::Deposit => self.deposit(&transaction),
            TransactionKind::Withdrawal => self.withdraw(&transaction),
            TransactionKind::Dispute => self.dispute(&transaction),
            kind @ (TransactionKind::Resolve | TransactionKind::Chargeback) => {
                Err(EngineError::Unsupported(kind))
            }
        }
    }

    fn deposit(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let amount = transaction.amount.ok_or(EngineError::MissingAmount)?;
        if self.deposits.contains_key(&transaction.tx) {
            return Err(EngineError::DuplicateTransaction);
        }
        self.account_mut(transaction.client).deposit(amount)?;
        self.deposits.insert(
            transaction.tx,
            DepositRecord {
                client: transaction.client,
                amount,
                state: DepositState::Normal,
            },
        );
        Ok(())
    }

    fn withdraw(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let amount = transaction.amount.ok_or(EngineError::MissingAmount)?;
        self.account_mut(transaction.client).withdraw(amount)?;
        Ok(())
    }

    fn dispute(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let record = self
            .deposits
            .get_mut(&transaction.tx)
            .ok_or(EngineError::UnknownTransaction)?;
        if record.client != transaction.client {
            return Err(EngineError::ClientMismatch);
        }
        if record.state != DepositState::Normal {
            return Err(EngineError::AlreadyDisputed);
        }

        self.accounts
            .entry(record.client)
            .or_default()
            .hold(record.amount)?;
        record.state = DepositState::Disputed;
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

    fn tx(kind: TransactionKind, client: ClientId, tx: TxId, value: Option<&str>) -> Transaction {
        Transaction {
            kind,
            client,
            tx,
            amount: value.map(amount),
        }
    }

    fn account(engine: &Engine, client: ClientId) -> Account {
        let (_, account) = engine
            .accounts()
            .find(|&(id, _)| id == client)
            .expect("account exists");
        *account
    }

    fn balance(engine: &Engine, client: ClientId) -> (Amount, Amount) {
        let account = account(engine, client);
        (account.available(), account.total().unwrap())
    }

    fn engine_with_deposit(client: ClientId, tx: TxId, value: &str) -> Engine {
        let mut engine = Engine::new();
        engine
            .process(self::tx(TransactionKind::Deposit, client, tx, Some(value)))
            .unwrap();
        engine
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

        assert_eq!(
            results[4],
            Err(EngineError::Account(AccountError::InsufficientFunds))
        );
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

        assert_eq!(
            result,
            Err(EngineError::Account(AccountError::InsufficientFunds))
        );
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
    fn reports_resolve_and_chargeback_as_unsupported() {
        let mut engine = Engine::new();
        for kind in [TransactionKind::Resolve, TransactionKind::Chargeback] {
            assert_eq!(
                engine.process(tx(kind, 1, 1, None)),
                Err(EngineError::Unsupported(kind))
            );
        }
    }

    #[test]
    fn dispute_holds_the_deposit_and_keeps_total() {
        let mut engine = engine_with_deposit(1, 1, "10");

        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available(), Amount::ZERO);
        assert_eq!(account.held(), amount("10"));
        assert_eq!(account.total(), Ok(amount("10")));
    }

    #[test]
    fn dispute_of_unknown_transaction_is_rejected_and_changes_nothing() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Dispute, 1, 99, None));

        assert_eq!(result, Err(EngineError::UnknownTransaction));
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
    }

    #[test]
    fn dispute_from_another_client_is_rejected_and_creates_no_account() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Dispute, 2, 1, None));

        assert_eq!(result, Err(EngineError::ClientMismatch));
        assert_eq!(account(&engine, 1).held(), Amount::ZERO);
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn disputing_twice_is_rejected() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Dispute, 1, 1, None));

        assert_eq!(result, Err(EngineError::AlreadyDisputed));
        assert_eq!(account(&engine, 1).held(), amount("10"));
    }

    #[test]
    fn dispute_after_partial_withdrawal_makes_available_negative() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("8")))
            .unwrap();

        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available().to_string(), "-8.0000");
        assert_eq!(account.held(), amount("10"));
        assert_eq!(account.total(), Ok(amount("2")));
    }

    #[test]
    fn withdrawals_cannot_be_disputed() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("4")))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Dispute, 1, 2, None));

        assert_eq!(result, Err(EngineError::UnknownTransaction));
        assert_eq!(account(&engine, 1).held(), Amount::ZERO);
    }

    #[test]
    fn duplicate_deposit_id_is_rejected_and_changes_nothing() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Deposit, 1, 1, Some("5")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
    }
}

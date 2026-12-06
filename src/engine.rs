use std::collections::{HashMap, HashSet};

use thiserror::Error;

use crate::account::{Account, AccountError, ClientId};
use crate::amount::Amount;
use crate::transaction::{Transaction, TransactionKind, TxId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EngineError {
    #[error("transaction has no amount")]
    MissingAmount,
    #[error("amount must be greater than zero")]
    ZeroAmount,
    #[error("account is locked")]
    AccountLocked,
    #[error("transaction id is already in use")]
    DuplicateTransaction,
    #[error("referenced transaction does not exist")]
    UnknownTransaction,
    #[error("referenced transaction belongs to another client")]
    ClientMismatch,
    #[error("transaction is already disputed")]
    AlreadyDisputed,
    #[error("transaction is not under dispute")]
    NotDisputed,
    #[error(transparent)]
    Account(#[from] AccountError),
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
    /// IDs of every accepted deposit and withdrawal, so a repeated row is
    /// rejected instead of being applied twice.
    seen: HashSet<TxId>,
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
        self.ensure_unlocked(transaction.client)?;
        match transaction.kind {
            TransactionKind::Deposit => self.deposit(&transaction),
            TransactionKind::Withdrawal => self.withdraw(&transaction),
            TransactionKind::Dispute => self.dispute(&transaction),
            TransactionKind::Resolve => self.resolve(&transaction),
            TransactionKind::Chargeback => self.chargeback(&transaction),
        }
    }

    fn deposit(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let amount = positive_amount(transaction)?;
        self.ensure_new(transaction.tx)?;
        self.account_mut(transaction.client).deposit(amount)?;
        self.seen.insert(transaction.tx);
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
        let amount = positive_amount(transaction)?;
        self.ensure_new(transaction.tx)?;
        self.accounts
            .get_mut(&transaction.client)
            .ok_or(AccountError::InsufficientFunds)?
            .withdraw(amount)?;
        self.seen.insert(transaction.tx);
        Ok(())
    }

    fn dispute(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let record = find_deposit(&mut self.deposits, transaction)?;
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

    fn resolve(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let record = find_deposit(&mut self.deposits, transaction)?;
        if record.state != DepositState::Disputed {
            return Err(EngineError::NotDisputed);
        }

        self.accounts
            .entry(record.client)
            .or_default()
            .release(record.amount)?;
        record.state = DepositState::Normal;
        Ok(())
    }

    fn chargeback(&mut self, transaction: &Transaction) -> Result<(), EngineError> {
        let record = find_deposit(&mut self.deposits, transaction)?;
        if record.state != DepositState::Disputed {
            return Err(EngineError::NotDisputed);
        }

        self.accounts
            .entry(record.client)
            .or_default()
            .chargeback(record.amount)?;
        self.deposits.remove(&transaction.tx);
        Ok(())
    }

    fn ensure_new(&self, tx: TxId) -> Result<(), EngineError> {
        if self.seen.contains(&tx) {
            return Err(EngineError::DuplicateTransaction);
        }
        Ok(())
    }

    fn ensure_unlocked(&self, client: ClientId) -> Result<(), EngineError> {
        match self.accounts.get(&client) {
            Some(account) if account.is_locked() => Err(EngineError::AccountLocked),
            _ => Ok(()),
        }
    }

    fn account_mut(&mut self, client: ClientId) -> &mut Account {
        self.accounts.entry(client).or_default()
    }
}

/// The amount of a deposit or withdrawal, which must be present and above zero.
fn positive_amount(transaction: &Transaction) -> Result<Amount, EngineError> {
    match transaction.amount {
        None => Err(EngineError::MissingAmount),
        Some(amount) if amount == Amount::ZERO => Err(EngineError::ZeroAmount),
        Some(amount) => Ok(amount),
    }
}

/// Finds the deposit a dispute-style transaction refers to, checking that it
/// exists and belongs to the client named in the transaction.
fn find_deposit<'a>(
    deposits: &'a mut HashMap<TxId, DepositRecord>,
    transaction: &Transaction,
) -> Result<&'a mut DepositRecord, EngineError> {
    let record = deposits
        .get_mut(&transaction.tx)
        .ok_or(EngineError::UnknownTransaction)?;
    if record.client != transaction.client {
        return Err(EngineError::ClientMismatch);
    }
    Ok(record)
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
    fn withdrawal_for_an_unknown_client_is_rejected_and_creates_no_account() {
        let mut engine = Engine::new();

        let result = engine.process(tx(TransactionKind::Withdrawal, 7, 1, Some("5")));

        assert_eq!(
            result,
            Err(EngineError::Account(AccountError::InsufficientFunds))
        );
        assert_eq!(engine.accounts().count(), 0);
    }

    #[test]
    fn deposit_that_would_overflow_total_is_rejected_and_total_stays_readable() {
        let max = "922337203685477.5807";
        let mut engine = engine_with_deposit(1, 1, max);
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Deposit, 1, 2, Some(max)));

        assert_eq!(result, Err(EngineError::Account(AccountError::Overflow)));
        assert_eq!(account(&engine, 1).total(), Ok(amount(max)));
    }

    #[test]
    fn zero_deposit_is_rejected_and_creates_no_account() {
        let mut engine = Engine::new();

        let result = engine.process(tx(TransactionKind::Deposit, 1, 1, Some("0.0")));

        assert_eq!(result, Err(EngineError::ZeroAmount));
        assert_eq!(engine.accounts().count(), 0);
    }

    #[test]
    fn zero_withdrawal_is_rejected_for_known_and_unknown_clients() {
        let mut engine = engine_with_deposit(1, 1, "10");

        assert_eq!(
            engine.process(tx(TransactionKind::Withdrawal, 1, 2, Some("0"))),
            Err(EngineError::ZeroAmount)
        );
        assert_eq!(
            engine.process(tx(TransactionKind::Withdrawal, 9, 3, Some("0"))),
            Err(EngineError::ZeroAmount)
        );
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn rejected_zero_amount_does_not_use_up_its_id() {
        let mut engine = Engine::new();
        assert_eq!(
            engine.process(tx(TransactionKind::Deposit, 1, 1, Some("0"))),
            Err(EngineError::ZeroAmount)
        );

        engine
            .process(tx(TransactionKind::Deposit, 1, 1, Some("5")))
            .unwrap();

        assert_eq!(balance(&engine, 1), (amount("5"), amount("5")));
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
    fn dispute_uses_the_deposit_amount_not_the_row_amount() {
        let mut engine = engine_with_deposit(1, 1, "10");

        engine
            .process(tx(TransactionKind::Dispute, 1, 1, Some("99")))
            .unwrap();

        assert_eq!(account(&engine, 1).held(), amount("10"));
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
    fn repeated_withdrawal_is_rejected_and_not_debited_twice() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("4")))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Withdrawal, 1, 2, Some("4")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(balance(&engine, 1), (amount("6"), amount("6")));
    }

    #[test]
    fn withdrawal_cannot_reuse_a_deposit_id() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Withdrawal, 1, 1, Some("1")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
    }

    #[test]
    fn deposit_cannot_reuse_a_withdrawal_id() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("4")))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Deposit, 2, 2, Some("1")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn rejected_withdrawal_does_not_use_up_its_id() {
        let mut engine = engine_with_deposit(1, 1, "1");
        assert_eq!(
            engine.process(tx(TransactionKind::Withdrawal, 1, 2, Some("5"))),
            Err(EngineError::Account(AccountError::InsufficientFunds))
        );

        engine
            .process(tx(TransactionKind::Deposit, 1, 3, Some("10")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("5")))
            .unwrap();

        assert_eq!(balance(&engine, 1), (amount("6"), amount("6")));
    }

    #[test]
    fn id_of_a_charged_back_deposit_cannot_be_reused() {
        let mut engine = disputed_engine();
        engine
            .process(tx(TransactionKind::Chargeback, 1, 1, None))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Deposit, 2, 1, Some("1")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn duplicate_deposit_id_is_rejected_and_changes_nothing() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Deposit, 1, 1, Some("5")));

        assert_eq!(result, Err(EngineError::DuplicateTransaction));
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
    }

    fn disputed_engine() -> Engine {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();
        engine
    }

    #[test]
    fn resolve_releases_held_funds_back_to_available() {
        let mut engine = disputed_engine();

        engine
            .process(tx(TransactionKind::Resolve, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available(), amount("10"));
        assert_eq!(account.held(), Amount::ZERO);
        assert_eq!(account.total(), Ok(amount("10")));
    }

    #[test]
    fn resolve_of_unknown_transaction_is_rejected() {
        let mut engine = disputed_engine();

        let result = engine.process(tx(TransactionKind::Resolve, 1, 99, None));

        assert_eq!(result, Err(EngineError::UnknownTransaction));
        assert_eq!(account(&engine, 1).held(), amount("10"));
    }

    #[test]
    fn resolve_from_another_client_is_rejected_and_creates_no_account() {
        let mut engine = disputed_engine();

        let result = engine.process(tx(TransactionKind::Resolve, 2, 1, None));

        assert_eq!(result, Err(EngineError::ClientMismatch));
        assert_eq!(account(&engine, 1).held(), amount("10"));
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn resolve_without_dispute_is_rejected() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Resolve, 1, 1, None));

        assert_eq!(result, Err(EngineError::NotDisputed));
        assert_eq!(balance(&engine, 1), (amount("10"), amount("10")));
    }

    #[test]
    fn second_resolve_is_rejected() {
        let mut engine = disputed_engine();
        engine
            .process(tx(TransactionKind::Resolve, 1, 1, None))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Resolve, 1, 1, None));

        assert_eq!(result, Err(EngineError::NotDisputed));
        assert_eq!(account(&engine, 1).available(), amount("10"));
    }

    #[test]
    fn deposit_can_be_disputed_again_after_a_resolve() {
        let mut engine = disputed_engine();
        engine
            .process(tx(TransactionKind::Resolve, 1, 1, None))
            .unwrap();

        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available(), Amount::ZERO);
        assert_eq!(account.held(), amount("10"));
    }

    #[test]
    fn resolve_after_partial_withdrawal_restores_the_real_balance() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("8")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();
        assert_eq!(account(&engine, 1).available().to_string(), "-8.0000");

        engine
            .process(tx(TransactionKind::Resolve, 1, 1, None))
            .unwrap();

        assert_eq!(balance(&engine, 1), (amount("2"), amount("2")));
    }

    #[test]
    fn chargeback_removes_the_deposit_and_locks_the_account() {
        let mut engine = disputed_engine();

        engine
            .process(tx(TransactionKind::Chargeback, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available(), Amount::ZERO);
        assert_eq!(account.held(), Amount::ZERO);
        assert_eq!(account.total(), Ok(Amount::ZERO));
        assert!(account.is_locked());
    }

    #[test]
    fn chargeback_only_affects_the_disputed_deposit() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Deposit, 1, 2, Some("5")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        engine
            .process(tx(TransactionKind::Chargeback, 1, 1, None))
            .unwrap();

        assert_eq!(balance(&engine, 1), (amount("5"), amount("5")));
    }

    #[test]
    fn chargeback_after_partial_withdrawal_leaves_a_negative_balance() {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Withdrawal, 1, 2, Some("8")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();

        engine
            .process(tx(TransactionKind::Chargeback, 1, 1, None))
            .unwrap();

        let account = account(&engine, 1);
        assert_eq!(account.available().to_string(), "-8.0000");
        assert_eq!(account.total().unwrap().to_string(), "-8.0000");
        assert!(account.is_locked());
    }

    #[test]
    fn chargeback_of_unknown_transaction_is_rejected_and_locks_nothing() {
        let mut engine = disputed_engine();

        let result = engine.process(tx(TransactionKind::Chargeback, 1, 99, None));

        assert_eq!(result, Err(EngineError::UnknownTransaction));
        assert!(!account(&engine, 1).is_locked());
    }

    #[test]
    fn chargeback_from_another_client_is_rejected_and_locks_nothing() {
        let mut engine = disputed_engine();

        let result = engine.process(tx(TransactionKind::Chargeback, 2, 1, None));

        assert_eq!(result, Err(EngineError::ClientMismatch));
        assert!(!account(&engine, 1).is_locked());
        assert_eq!(engine.accounts().count(), 1);
    }

    #[test]
    fn chargeback_without_dispute_is_rejected_and_locks_nothing() {
        let mut engine = engine_with_deposit(1, 1, "10");

        let result = engine.process(tx(TransactionKind::Chargeback, 1, 1, None));

        assert_eq!(result, Err(EngineError::NotDisputed));
        assert!(!account(&engine, 1).is_locked());
    }

    #[test]
    fn chargeback_after_resolve_is_rejected() {
        let mut engine = disputed_engine();
        engine
            .process(tx(TransactionKind::Resolve, 1, 1, None))
            .unwrap();

        let result = engine.process(tx(TransactionKind::Chargeback, 1, 1, None));

        assert_eq!(result, Err(EngineError::NotDisputed));
        assert!(!account(&engine, 1).is_locked());
    }

    fn locked_engine() -> Engine {
        let mut engine = engine_with_deposit(1, 1, "10");
        engine
            .process(tx(TransactionKind::Deposit, 1, 2, Some("5")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Dispute, 1, 1, None))
            .unwrap();
        engine
            .process(tx(TransactionKind::Chargeback, 1, 1, None))
            .unwrap();
        engine
    }

    #[test]
    fn locked_account_rejects_deposits_and_changes_nothing() {
        let mut engine = locked_engine();
        let before = account(&engine, 1);

        let result = engine.process(tx(TransactionKind::Deposit, 1, 3, Some("2")));

        assert_eq!(result, Err(EngineError::AccountLocked));
        assert_eq!(account(&engine, 1), before);
    }

    #[test]
    fn locked_account_rejects_withdrawals_and_changes_nothing() {
        let mut engine = locked_engine();
        let before = account(&engine, 1);

        let result = engine.process(tx(TransactionKind::Withdrawal, 1, 3, Some("1")));

        assert_eq!(result, Err(EngineError::AccountLocked));
        assert_eq!(account(&engine, 1), before);
    }

    #[test]
    fn locking_one_account_does_not_affect_other_clients() {
        let mut engine = locked_engine();

        engine
            .process(tx(TransactionKind::Deposit, 2, 3, Some("2")))
            .unwrap();
        engine
            .process(tx(TransactionKind::Withdrawal, 2, 4, Some("1")))
            .unwrap();

        assert_eq!(balance(&engine, 2), (amount("1"), amount("1")));
        assert!(!account(&engine, 2).is_locked());
    }

    #[test]
    fn locked_account_rejects_every_kind_of_transaction() {
        let mut engine = locked_engine();
        engine
            .process(tx(TransactionKind::Deposit, 2, 3, Some("1")))
            .unwrap();
        let before = account(&engine, 1);

        for row in [
            tx(TransactionKind::Deposit, 1, 4, Some("1")),
            tx(TransactionKind::Withdrawal, 1, 5, Some("1")),
            tx(TransactionKind::Dispute, 1, 2, None),
            tx(TransactionKind::Resolve, 1, 2, None),
            tx(TransactionKind::Chargeback, 1, 2, None),
        ] {
            assert_eq!(engine.process(row), Err(EngineError::AccountLocked));
        }

        assert_eq!(account(&engine, 1), before);
    }

    #[test]
    fn funds_under_dispute_stay_held_when_the_account_locks() {
        let mut engine = engine_with_deposit(1, 1, "10");
        for row in [
            tx(TransactionKind::Deposit, 1, 2, Some("5")),
            tx(TransactionKind::Dispute, 1, 1, None),
            tx(TransactionKind::Dispute, 1, 2, None),
            tx(TransactionKind::Chargeback, 1, 1, None),
        ] {
            engine.process(row).unwrap();
        }

        assert_eq!(
            engine.process(tx(TransactionKind::Resolve, 1, 2, None)),
            Err(EngineError::AccountLocked)
        );
        let account = account(&engine, 1);
        assert_eq!(account.held(), amount("5"));
        assert!(account.is_locked());
    }
}

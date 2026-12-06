use thiserror::Error;

use crate::amount::Amount;

pub type ClientId = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccountError {
    #[error("insufficient available funds")]
    InsufficientFunds,
    #[error("balance overflow")]
    Overflow,
}

/// A client's single asset account. `total` is always `available + held`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Account {
    available: Amount,
    held: Amount,
    locked: bool,
}

impl Account {
    #[cfg(test)]
    pub(crate) fn with_balances(available: Amount, held: Amount) -> Self {
        Self {
            available,
            held,
            locked: false,
        }
    }

    pub fn available(&self) -> Amount {
        self.available
    }

    pub fn held(&self) -> Amount {
        self.held
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn total(&self) -> Result<Amount, AccountError> {
        self.available
            .checked_add(self.held)
            .ok_or(AccountError::Overflow)
    }

    pub fn deposit(&mut self, amount: Amount) -> Result<(), AccountError> {
        let available = self
            .available
            .checked_add(amount)
            .ok_or(AccountError::Overflow)?;
        // `total` must stay representable, or the account could no longer be
        // written to the output.
        available
            .checked_add(self.held)
            .ok_or(AccountError::Overflow)?;
        self.available = available;
        Ok(())
    }

    /// Moves funds from available to held. `available` may become negative if
    /// the funds were already withdrawn; `total` is unchanged.
    pub fn hold(&mut self, amount: Amount) -> Result<(), AccountError> {
        let available = self
            .available
            .checked_sub(amount)
            .ok_or(AccountError::Overflow)?;
        let held = self
            .held
            .checked_add(amount)
            .ok_or(AccountError::Overflow)?;
        self.available = available;
        self.held = held;
        Ok(())
    }

    /// Moves funds from held back to available; `total` is unchanged.
    pub fn release(&mut self, amount: Amount) -> Result<(), AccountError> {
        let held = self
            .held
            .checked_sub(amount)
            .ok_or(AccountError::Overflow)?;
        let available = self
            .available
            .checked_add(amount)
            .ok_or(AccountError::Overflow)?;
        self.held = held;
        self.available = available;
        Ok(())
    }

    /// Removes held funds for good and locks the account. `total` falls by the
    /// same amount.
    pub fn chargeback(&mut self, amount: Amount) -> Result<(), AccountError> {
        self.held = self
            .held
            .checked_sub(amount)
            .ok_or(AccountError::Overflow)?;
        self.locked = true;
        Ok(())
    }

    pub fn withdraw(&mut self, amount: Amount) -> Result<(), AccountError> {
        if amount > self.available {
            return Err(AccountError::InsufficientFunds);
        }
        self.available = self
            .available
            .checked_sub(amount)
            .ok_or(AccountError::Overflow)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(s: &str) -> Amount {
        s.parse().unwrap()
    }

    #[test]
    fn new_account_is_empty_and_unlocked() {
        let account = Account::default();
        assert_eq!(account.available(), Amount::ZERO);
        assert_eq!(account.held(), Amount::ZERO);
        assert_eq!(account.total(), Ok(Amount::ZERO));
        assert!(!account.is_locked());
    }

    #[test]
    fn deposit_increases_available_and_total() {
        let mut account = Account::default();
        account.deposit(amount("1.5")).unwrap();
        account.deposit(amount("2")).unwrap();
        assert_eq!(account.available(), amount("3.5"));
        assert_eq!(account.total(), Ok(amount("3.5")));
    }

    #[test]
    fn withdraw_decreases_available_and_total() {
        let mut account = Account::default();
        account.deposit(amount("3")).unwrap();
        account.withdraw(amount("1.5")).unwrap();
        assert_eq!(account.available(), amount("1.5"));
        assert_eq!(account.total(), Ok(amount("1.5")));
    }

    #[test]
    fn withdraw_of_entire_balance_is_allowed() {
        let mut account = Account::default();
        account.deposit(amount("2")).unwrap();
        account.withdraw(amount("2")).unwrap();
        assert_eq!(account.available(), Amount::ZERO);
    }

    #[test]
    fn withdraw_with_insufficient_funds_changes_nothing() {
        let mut account = Account::default();
        account.deposit(amount("1")).unwrap();
        let before = account;
        assert_eq!(
            account.withdraw(amount("1.0001")),
            Err(AccountError::InsufficientFunds)
        );
        assert_eq!(account, before);
    }

    #[test]
    fn hold_moves_funds_to_held_and_keeps_total() {
        let mut account = Account::default();
        account.deposit(amount("5")).unwrap();
        account.hold(amount("2")).unwrap();
        assert_eq!(account.available(), amount("3"));
        assert_eq!(account.held(), amount("2"));
        assert_eq!(account.total(), Ok(amount("5")));
    }

    #[test]
    fn hold_can_make_available_negative() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.withdraw(amount("8")).unwrap();
        account.hold(amount("10")).unwrap();
        assert_eq!(account.available().to_string(), "-8.0000");
        assert_eq!(account.held(), amount("10"));
        assert_eq!(account.total(), Ok(amount("2")));
    }

    #[test]
    fn release_moves_funds_back_to_available() {
        let mut account = Account::default();
        account.deposit(amount("5")).unwrap();
        account.hold(amount("2")).unwrap();
        account.release(amount("2")).unwrap();
        assert_eq!(account.available(), amount("5"));
        assert_eq!(account.held(), Amount::ZERO);
        assert_eq!(account.total(), Ok(amount("5")));
    }

    #[test]
    fn chargeback_removes_held_funds_and_locks_the_account() {
        let mut account = Account::default();
        account.deposit(amount("5")).unwrap();
        account.hold(amount("2")).unwrap();
        account.chargeback(amount("2")).unwrap();
        assert_eq!(account.available(), amount("3"));
        assert_eq!(account.held(), Amount::ZERO);
        assert_eq!(account.total(), Ok(amount("3")));
        assert!(account.is_locked());
    }

    #[test]
    fn hold_that_would_underflow_available_is_rejected() {
        let max = amount("922337203685477.5807");
        let very_negative = Amount::ZERO.checked_sub(max).unwrap();
        let mut account = Account::with_balances(very_negative, Amount::ZERO);
        let before = account;

        assert_eq!(account.hold(amount("0.0002")), Err(AccountError::Overflow));
        assert_eq!(account, before);
    }

    #[test]
    fn hold_that_would_overflow_held_is_rejected() {
        let max = amount("922337203685477.5807");
        let mut account = Account::with_balances(amount("5"), max);
        let before = account;

        assert_eq!(account.hold(amount("0.0001")), Err(AccountError::Overflow));
        assert_eq!(account, before);
    }

    #[test]
    fn deposit_that_would_overflow_total_is_rejected() {
        let max = amount("922337203685477.5807");
        let mut account = Account::default();
        account.deposit(max).unwrap();
        account.hold(max).unwrap();
        let before = account;

        assert_eq!(account.deposit(max), Err(AccountError::Overflow));
        assert_eq!(account, before);
        assert_eq!(account.total(), Ok(max));
    }

    #[test]
    fn deposit_overflow_changes_nothing() {
        let mut account = Account::default();
        account.deposit(amount("900000000000000")).unwrap();
        let before = account;
        assert_eq!(
            account.deposit(amount("900000000000000")),
            Err(AccountError::Overflow)
        );
        assert_eq!(account, before);
    }
}

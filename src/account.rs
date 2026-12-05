use std::fmt;

use crate::amount::Amount;

pub type ClientId = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountError {
    InsufficientFunds,
    Overflow,
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::InsufficientFunds => "insufficient available funds",
            Self::Overflow => "balance overflow",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for AccountError {}

/// A client's single asset account. `total` is always `available + held`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Account {
    available: Amount,
    held: Amount,
    locked: bool,
}

impl Account {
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
        self.available = self
            .available
            .checked_add(amount)
            .ok_or(AccountError::Overflow)?;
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

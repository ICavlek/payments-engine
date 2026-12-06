use std::collections::HashSet;

use thiserror::Error;

use crate::transaction::TxId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdError {
    #[error("transaction id is already in use")]
    Duplicate,
}

/// Remembers the ID of every deposit and withdrawal so that a repeated row,
/// for example one the partner resent, is rejected instead of being applied
/// twice.
///
/// The first appearance of an ID consumes it, whatever happens to that row
/// afterwards: the specification says IDs are globally unique, so any second
/// use is an error. It lives next to the reader, which sees every row once and
/// in file order, so the check is exact and needs no locks.
#[derive(Debug, Default)]
pub struct IdRegistry {
    seen: HashSet<TxId>,
}

impl IdRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn admit(&mut self, tx: TxId) -> Result<(), IdError> {
        if self.seen.insert(tx) {
            Ok(())
        } else {
            Err(IdError::Duplicate)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_id_is_admitted() {
        let mut ids = IdRegistry::new();

        assert_eq!(ids.admit(1), Ok(()));
        assert_eq!(ids.admit(2), Ok(()));
    }

    #[test]
    fn a_repeated_id_is_rejected() {
        let mut ids = IdRegistry::new();
        ids.admit(7).unwrap();

        assert_eq!(ids.admit(7), Err(IdError::Duplicate));
        assert_eq!(ids.admit(7), Err(IdError::Duplicate));
    }
}

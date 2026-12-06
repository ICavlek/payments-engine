use std::collections::HashSet;

use thiserror::Error;
use tracing::{error, warn};

use crate::config::Config;
use crate::transaction::TxId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdError {
    #[error("transaction id is already in use")]
    Duplicate,
    #[error(
        "capacity exceeded: {limit} transaction IDs are tracked, which is the limit \
         (raise max_tracked_transactions or split the input)"
    )]
    CapacityExceeded { limit: u64 },
    #[error("cannot reserve memory for {requested} transaction IDs")]
    CannotReserve { requested: u64 },
}

/// Share of the limit at which the second, louder warning is logged.
const ERROR_PERCENT: u8 = 95;

/// Remembers the ID of every deposit and withdrawal so that a repeated row,
/// for example one the partner resent, is rejected instead of being applied
/// twice.
///
/// The first appearance of an ID consumes it, whatever happens to that row
/// afterwards: the specification says IDs are globally unique, so any second
/// use is an error. It lives next to the reader, which sees every row once and
/// in file order, so the check is exact and needs no locks.
///
/// The set grows with the input and IDs are never forgotten, because
/// forgetting one would let a resend be applied twice. So it has a limit: a
/// warning is logged once at `warn_percent` of it and once at 95%, and a new ID
/// beyond the limit is an error that must stop the run, never a skipped row.
#[derive(Debug)]
pub struct IdRegistry {
    seen: HashSet<TxId>,
    limit: u64,
    warn_percent: u8,
    warn_at: u64,
    error_at: u64,
    warned: bool,
    errored: bool,
}

impl IdRegistry {
    /// `preallocate` IDs worth of memory are reserved up front, so the set never
    /// has to double (briefly needing both the old and the new table), and a
    /// machine without the memory fails here, at startup.
    pub fn new(limit: u64, warn_percent: u8, preallocate: u64) -> Result<Self, IdError> {
        let mut seen = HashSet::new();
        seen.try_reserve(preallocate as usize)
            .map_err(|_| IdError::CannotReserve {
                requested: preallocate,
            })?;
        Ok(Self {
            seen,
            limit,
            warn_percent,
            warn_at: share_of(limit, warn_percent),
            error_at: share_of(limit, ERROR_PERCENT),
            warned: false,
            errored: false,
        })
    }

    pub fn from_config(config: &Config) -> Result<Self, IdError> {
        Self::new(
            config.max_tracked_transactions,
            config.capacity_warning_percent,
            config.preallocate_tracked_transactions,
        )
    }

    pub fn admit(&mut self, tx: TxId) -> Result<(), IdError> {
        if self.seen.contains(&tx) {
            return Err(IdError::Duplicate);
        }
        if self.seen.len() as u64 >= self.limit {
            return Err(IdError::CapacityExceeded { limit: self.limit });
        }
        self.seen.insert(tx);
        self.warn_when_filling_up();
        Ok(())
    }

    fn warn_when_filling_up(&mut self) {
        let tracked = self.seen.len() as u64;
        if !self.warned && tracked >= self.warn_at {
            self.warned = true;
            warn!(
                tracked,
                limit = self.limit,
                percent = self.warn_percent,
                "tracked transaction IDs reached the warning level"
            );
        }
        if !self.errored && tracked >= self.error_at {
            self.errored = true;
            error!(
                tracked,
                limit = self.limit,
                percent = ERROR_PERCENT,
                "tracked transaction IDs reached 95% of the limit"
            );
        }
    }
}

fn share_of(limit: u64, percent: u8) -> u64 {
    (u128::from(limit) * u128::from(percent) / 100) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(limit: u64) -> IdRegistry {
        IdRegistry::new(limit, 80, 0).unwrap()
    }

    #[test]
    fn a_new_id_is_admitted() {
        let mut ids = registry(10);

        assert_eq!(ids.admit(1), Ok(()));
        assert_eq!(ids.admit(2), Ok(()));
    }

    #[test]
    fn a_repeated_id_is_rejected() {
        let mut ids = registry(10);
        ids.admit(7).unwrap();

        assert_eq!(ids.admit(7), Err(IdError::Duplicate));
        assert_eq!(ids.admit(7), Err(IdError::Duplicate));
    }

    #[test]
    fn a_new_id_beyond_the_limit_is_a_capacity_error() {
        let mut ids = registry(3);
        for tx in 1..=3 {
            ids.admit(tx).unwrap();
        }

        assert_eq!(ids.admit(4), Err(IdError::CapacityExceeded { limit: 3 }));
    }

    #[test]
    fn a_repeat_at_the_limit_is_a_duplicate_and_not_a_capacity_error() {
        let mut ids = registry(3);
        for tx in 1..=3 {
            ids.admit(tx).unwrap();
        }

        assert_eq!(ids.admit(2), Err(IdError::Duplicate));
    }

    #[test]
    fn the_capacity_error_names_the_limit_and_what_to_do() {
        let message = IdError::CapacityExceeded { limit: 50 }.to_string();

        assert!(message.contains("capacity exceeded"));
        assert!(message.contains("50"));
        assert!(message.contains("max_tracked_transactions"));
    }

    #[test]
    fn the_warning_levels_are_shares_of_the_limit() {
        assert_eq!(share_of(10, 80), 8);
        assert_eq!(share_of(10, ERROR_PERCENT), 9);
        assert_eq!(share_of(50_000_000, 80), 40_000_000);
        assert_eq!(share_of(u32::MAX as u64, 94), 4_037_269_257);
    }

    #[test]
    fn memory_that_cannot_be_reserved_fails_at_startup() {
        let result = IdRegistry::new(u64::MAX, 80, u64::MAX);

        assert_eq!(
            result.unwrap_err(),
            IdError::CannotReserve {
                requested: u64::MAX
            }
        );
    }

    #[test]
    fn reserving_memory_up_front_still_admits_ids() {
        let mut ids = IdRegistry::new(1_000, 80, 1_000).unwrap();

        assert_eq!(ids.admit(1), Ok(()));
        assert_eq!(ids.admit(1), Err(IdError::Duplicate));
    }
}

use thiserror::Error;

const SHARDS: Bounds = Bounds { min: 1, max: 1_024 };
const WORKER_THREADS: Bounds = Bounds { min: 1, max: 256 };
const BATCH_SIZE: Bounds = Bounds {
    min: 1,
    max: 1_000_000,
};
const CHANNEL_CAPACITY: Bounds = Bounds { min: 1, max: 1_024 };
const TRACKED_TRANSACTIONS: Bounds = Bounds {
    min: 1,
    max: u32::MAX as u64,
};

const DEFAULT_SHARDS: usize = 4;
const DEFAULT_BATCH_SIZE: usize = 4_096;
const DEFAULT_CHANNEL_CAPACITY: usize = 4;
const DEFAULT_MAX_TRACKED_TRANSACTIONS: u64 = 50_000_000;

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min: u64,
    max: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConfigError {
    #[error("{setting} must be between {min} and {max}, got {value}")]
    OutOfRange {
        setting: &'static str,
        value: u64,
        min: u64,
        max: u64,
    },
}

/// Tunable settings of the engine. Every field has a default, so the program
/// runs without any configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Partitions of clients. Each shard owns an engine and a channel.
    pub shards: usize,
    /// Threads that run the shard tasks.
    pub worker_threads: usize,
    /// Rows read per chunk before it is split between the shards.
    pub batch_size: usize,
    /// Batches queued per shard before the reader has to wait.
    pub channel_capacity: usize,
    /// Most deposits and transaction IDs the engines may remember in total.
    pub max_tracked_transactions: u64,
}

impl Default for Config {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self {
            shards: DEFAULT_SHARDS,
            worker_threads: cpus.clamp(WORKER_THREADS.min as usize, WORKER_THREADS.max as usize),
            batch_size: DEFAULT_BATCH_SIZE,
            channel_capacity: DEFAULT_CHANNEL_CAPACITY,
            max_tracked_transactions: DEFAULT_MAX_TRACKED_TRANSACTIONS,
        }
    }
}

impl Config {
    /// Checks every setting against its allowed range, so a typo such as
    /// `shards = 0` or `shards = 100000` fails at startup with a clear message.
    pub fn validate(self) -> Result<Self, ConfigError> {
        check("shards", self.shards as u64, SHARDS)?;
        check("worker_threads", self.worker_threads as u64, WORKER_THREADS)?;
        check("batch_size", self.batch_size as u64, BATCH_SIZE)?;
        check(
            "channel_capacity",
            self.channel_capacity as u64,
            CHANNEL_CAPACITY,
        )?;
        check(
            "max_tracked_transactions",
            self.max_tracked_transactions,
            TRACKED_TRANSACTIONS,
        )?;
        Ok(self)
    }
}

fn check(setting: &'static str, value: u64, bounds: Bounds) -> Result<(), ConfigError> {
    if (bounds.min..=bounds.max).contains(&value) {
        Ok(())
    } else {
        Err(ConfigError::OutOfRange {
            setting,
            value,
            min: bounds.min,
            max: bounds.max,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let config = Config::default();

        assert_eq!(config.clone().validate(), Ok(config));
    }

    #[test]
    fn defaults_match_the_documented_values() {
        let config = Config::default();

        assert_eq!(config.shards, 4);
        assert_eq!(config.batch_size, 4_096);
        assert_eq!(config.channel_capacity, 4);
        assert_eq!(config.max_tracked_transactions, 50_000_000);
        assert!(config.worker_threads >= 1);
    }

    #[test]
    fn accepts_the_bounds_themselves() {
        let lowest = Config {
            shards: 1,
            worker_threads: 1,
            batch_size: 1,
            channel_capacity: 1,
            max_tracked_transactions: 1,
        };
        let highest = Config {
            shards: 1_024,
            worker_threads: 256,
            batch_size: 1_000_000,
            channel_capacity: 1_024,
            max_tracked_transactions: u32::MAX as u64,
        };

        assert!(lowest.validate().is_ok());
        assert!(highest.validate().is_ok());
    }

    #[test]
    fn rejects_zero_in_every_setting() {
        type Zero = fn(&mut Config);
        let zeroed: [(&str, Zero); 5] = [
            ("shards", |c| c.shards = 0),
            ("worker_threads", |c| c.worker_threads = 0),
            ("batch_size", |c| c.batch_size = 0),
            ("channel_capacity", |c| c.channel_capacity = 0),
            ("max_tracked_transactions", |c| {
                c.max_tracked_transactions = 0
            }),
        ];

        for (name, zero) in zeroed {
            let mut config = Config::default();
            zero(&mut config);

            match config.validate() {
                Err(ConfigError::OutOfRange { setting, value, .. }) => {
                    assert_eq!(setting, name);
                    assert_eq!(value, 0);
                }
                other => panic!("{name}: expected an out-of-range error, got {other:?}"),
            }
        }
    }

    #[test]
    fn rejects_absurdly_large_values() {
        let config = Config {
            shards: 100_000,
            ..Config::default()
        };

        assert_eq!(
            config.validate(),
            Err(ConfigError::OutOfRange {
                setting: "shards",
                value: 100_000,
                min: 1,
                max: 1_024,
            })
        );
    }

    #[test]
    fn the_error_names_the_setting_the_value_and_the_range() {
        let error = Config {
            batch_size: 0,
            ..Config::default()
        }
        .validate()
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "batch_size must be between 1 and 1000000, got 0"
        );
    }
}

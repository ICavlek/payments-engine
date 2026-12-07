use std::path::{Path, PathBuf};

use clap::Args;
use serde::Deserialize;
use thiserror::Error;

const SHARDS: Bounds = Bounds { min: 1, max: 1_024 };
const WORKER_THREADS: Bounds = Bounds { min: 1, max: 256 };
const BATCH_SIZE: Bounds = Bounds {
    min: 1,
    max: 1_000_000,
};
const CHANNEL_CAPACITY: Bounds = Bounds { min: 1, max: 1_024 };
const CAPACITY_WARNING_PERCENT: Bounds = Bounds { min: 1, max: 94 };
const TRACKED_TRANSACTIONS: Bounds = Bounds {
    min: 1,
    max: u32::MAX as u64,
};

const DEFAULT_SHARDS: usize = 4;
const DEFAULT_WORKER_THREADS: usize = 4;
const DEFAULT_BATCH_SIZE: usize = 4_096;
const DEFAULT_CHANNEL_CAPACITY: usize = 64;
const DEFAULT_MAX_TRACKED_TRANSACTIONS: u64 = 50_000_000;
const DEFAULT_PREALLOCATE_TRACKED_TRANSACTIONS: u64 = DEFAULT_MAX_TRACKED_TRANSACTIONS;
const DEFAULT_PREALLOCATE_MAPS_SIZE: u64 = 29_360_128;
const DEFAULT_CAPACITY_WARNING_PERCENT: u8 = 80;
/// Client IDs are a `u16`, so there are at most this many accounts.
const MAX_ACCOUNTS: u64 = 65_536;
const DEFAULT_PREALLOCATE_ACCOUNTS: u64 = MAX_ACCOUNTS;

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
    /// Threads that run the shard tasks. A fixed default, so a run behaves the
    /// same on every machine; it matches the default shard count, so each
    /// shard can have a thread to itself.
    pub worker_threads: usize,
    /// Most rows a shard takes from its channel and applies per wake-up. It
    /// never waits for this many to arrive.
    pub batch_size: usize,
    /// Batches' worth of rows queued per shard (`channel_capacity x
    /// batch_size` rows) before the reader has to wait. A deeper queue lets a
    /// busy shard fall behind for a while without stalling the reader and,
    /// through it, the idle shards. With the defaults at most
    /// 4 x 64 x 4,096 = about a million rows are queued, roughly 25 MB.
    pub channel_capacity: usize,
    /// Most deposits and transaction IDs the engines may remember in total.
    pub max_tracked_transactions: u64,
    /// Transaction IDs to reserve room for at startup, so the set of used IDs
    /// never has to double (which briefly needs both the old and the new
    /// table). `0` turns it off. Reserving the whole limit means the memory is
    /// either available at startup or the run fails there, not hours later.
    pub preallocate_tracked_transactions: u64,
    /// Deposit records to reserve room for at startup, in total, split evenly
    /// between the shards. `0` turns it off. A hash table doubles in steps, so
    /// the default is the largest size that still fits a power-of-two table:
    /// 29,360,128 = 7/8 of 2^25 slots, which is 7,340,032 (7/8 of 2^23) per
    /// shard with the default 4 shards. A number just above a step costs as
    /// much as the next one.
    pub preallocate_maps_size: u64,
    /// Share of `max_tracked_transactions` at which a warning is logged once.
    /// A second, louder warning follows at 95%, so the maximum is 94.
    pub capacity_warning_percent: u8,
    /// Accounts to reserve room for at startup, in each engine. `0` turns it
    /// off. There can never be more than 65,536 accounts (a client ID is a
    /// `u16`), so reserving them all costs about 4 MB, whatever the input.
    pub preallocate_accounts: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            shards: DEFAULT_SHARDS,
            worker_threads: DEFAULT_WORKER_THREADS,
            batch_size: DEFAULT_BATCH_SIZE,
            channel_capacity: DEFAULT_CHANNEL_CAPACITY,
            max_tracked_transactions: DEFAULT_MAX_TRACKED_TRANSACTIONS,
            preallocate_tracked_transactions: DEFAULT_PREALLOCATE_TRACKED_TRANSACTIONS,
            preallocate_maps_size: DEFAULT_PREALLOCATE_MAPS_SIZE,
            capacity_warning_percent: DEFAULT_CAPACITY_WARNING_PERCENT,
            preallocate_accounts: DEFAULT_PREALLOCATE_ACCOUNTS,
        }
    }
}

/// Settings given on the command line, in the environment or in a file. Every
/// field is optional: what is not given keeps its default. A flag wins over
/// the environment variable, which wins over the file. In a file, a key that is
/// not a setting is an error, so a typo cannot go unnoticed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigOverrides {
    /// Partitions of clients, each with its own engine and channel
    #[arg(long, env = "PAYMENTS_SHARDS")]
    pub shards: Option<usize>,
    /// Threads that run the shard tasks
    #[arg(long, env = "PAYMENTS_WORKER_THREADS")]
    pub worker_threads: Option<usize>,
    /// Most rows a shard takes from its channel and applies per wake-up
    #[arg(long, env = "PAYMENTS_BATCH_SIZE")]
    pub batch_size: Option<usize>,
    /// Batches' worth of rows queued per shard (times batch size) before the reader waits
    #[arg(long, env = "PAYMENTS_CHANNEL_CAPACITY")]
    pub channel_capacity: Option<usize>,
    /// Most deposits and transaction IDs the engines may remember in total
    #[arg(long, env = "PAYMENTS_MAX_TRACKED_TRANSACTIONS")]
    pub max_tracked_transactions: Option<u64>,
    /// Transaction IDs to reserve room for at startup (0 turns it off)
    #[arg(long, env = "PAYMENTS_PREALLOCATE_TRACKED_TRANSACTIONS")]
    pub preallocate_tracked_transactions: Option<u64>,
    /// Deposit records to reserve room for at startup, in total (0 turns it off)
    #[arg(long, env = "PAYMENTS_PREALLOCATE_MAPS_SIZE")]
    pub preallocate_maps_size: Option<u64>,
    /// Percent of the tracked-transaction limit at which a warning is logged
    #[arg(long, env = "PAYMENTS_CAPACITY_WARNING_PERCENT")]
    pub capacity_warning_percent: Option<u8>,
    /// Accounts to reserve room for at startup, in each engine (0 turns it off)
    #[arg(long, env = "PAYMENTS_PREALLOCATE_ACCOUNTS")]
    pub preallocate_accounts: Option<u64>,
}

impl ConfigOverrides {
    /// Keeps the settings given here and takes the rest from `lower`.
    pub fn over(self, lower: ConfigOverrides) -> ConfigOverrides {
        ConfigOverrides {
            shards: self.shards.or(lower.shards),
            worker_threads: self.worker_threads.or(lower.worker_threads),
            batch_size: self.batch_size.or(lower.batch_size),
            channel_capacity: self.channel_capacity.or(lower.channel_capacity),
            max_tracked_transactions: self
                .max_tracked_transactions
                .or(lower.max_tracked_transactions),
            preallocate_tracked_transactions: self
                .preallocate_tracked_transactions
                .or(lower.preallocate_tracked_transactions),
            preallocate_maps_size: self.preallocate_maps_size.or(lower.preallocate_maps_size),
            capacity_warning_percent: self
                .capacity_warning_percent
                .or(lower.capacity_warning_percent),
            preallocate_accounts: self.preallocate_accounts.or(lower.preallocate_accounts),
        }
    }

    /// Reads the settings from a TOML file. The file was asked for, so a
    /// missing or invalid one is an error and never falls back to defaults.
    pub fn from_file(path: &Path) -> Result<Self, ConfigFileError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigFileError::Read {
            path: path.to_owned(),
            source,
        })?;
        toml::from_str(&text).map_err(|source| ConfigFileError::Parse {
            path: path.to_owned(),
            source,
        })
    }
}

#[derive(Debug, Error)]
pub enum ConfigFileError {
    #[error("cannot read the configuration file {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid configuration file {}:\n{source}", path.display())]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
}

impl Config {
    /// Builds the configuration from the defaults and whatever was given, then
    /// validates it.
    pub fn from_overrides(overrides: &ConfigOverrides) -> Result<Self, ConfigError> {
        let defaults = Self::default();
        Self {
            shards: overrides.shards.unwrap_or(defaults.shards),
            worker_threads: overrides.worker_threads.unwrap_or(defaults.worker_threads),
            batch_size: overrides.batch_size.unwrap_or(defaults.batch_size),
            channel_capacity: overrides
                .channel_capacity
                .unwrap_or(defaults.channel_capacity),
            max_tracked_transactions: overrides
                .max_tracked_transactions
                .unwrap_or(defaults.max_tracked_transactions),
            preallocate_tracked_transactions: overrides
                .preallocate_tracked_transactions
                .unwrap_or(defaults.preallocate_tracked_transactions),
            preallocate_maps_size: overrides
                .preallocate_maps_size
                .unwrap_or(defaults.preallocate_maps_size),
            capacity_warning_percent: overrides
                .capacity_warning_percent
                .unwrap_or(defaults.capacity_warning_percent),
            preallocate_accounts: overrides
                .preallocate_accounts
                .unwrap_or(defaults.preallocate_accounts),
        }
        .validate()
    }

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
        let up_to_the_limit = Bounds {
            min: 0,
            max: self.max_tracked_transactions,
        };
        check(
            "preallocate_tracked_transactions",
            self.preallocate_tracked_transactions,
            up_to_the_limit,
        )?;
        check(
            "preallocate_maps_size",
            self.preallocate_maps_size,
            up_to_the_limit,
        )?;
        check(
            "capacity_warning_percent",
            self.capacity_warning_percent as u64,
            CAPACITY_WARNING_PERCENT,
        )?;
        check(
            "preallocate_accounts",
            self.preallocate_accounts,
            Bounds {
                min: 0,
                max: MAX_ACCOUNTS,
            },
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
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct TestCli {
        #[command(flatten)]
        overrides: ConfigOverrides,
    }

    fn parse(args: &[&str]) -> ConfigOverrides {
        let args = std::iter::once("test").chain(args.iter().copied());
        TestCli::try_parse_from(args).unwrap().overrides
    }

    #[test]
    fn nothing_given_keeps_the_defaults() {
        let config = Config::from_overrides(&ConfigOverrides::default());

        assert_eq!(config, Ok(Config::default()));
    }

    #[test]
    fn given_values_replace_the_defaults_and_the_rest_stay() {
        let overrides = parse(&["--shards", "8", "--batch-size", "100"]);

        let config = Config::from_overrides(&overrides).unwrap();

        assert_eq!(config.shards, 8);
        assert_eq!(config.batch_size, 100);
        assert_eq!(config.channel_capacity, Config::default().channel_capacity);
    }

    #[test]
    fn every_setting_has_a_flag() {
        let overrides = parse(&[
            "--shards",
            "2",
            "--worker-threads",
            "3",
            "--batch-size",
            "4",
            "--channel-capacity",
            "5",
            "--max-tracked-transactions",
            "600",
            "--preallocate-tracked-transactions",
            "70",
            "--preallocate-maps-size",
            "8",
            "--capacity-warning-percent",
            "50",
            "--preallocate-accounts",
            "9",
        ]);

        assert_eq!(
            Config::from_overrides(&overrides),
            Ok(Config {
                shards: 2,
                worker_threads: 3,
                batch_size: 4,
                channel_capacity: 5,
                max_tracked_transactions: 600,
                preallocate_tracked_transactions: 70,
                preallocate_maps_size: 8,
                capacity_warning_percent: 50,
                preallocate_accounts: 9,
            })
        );
    }

    #[test]
    fn given_values_are_validated() {
        let overrides = parse(&["--shards", "0"]);

        assert_eq!(
            Config::from_overrides(&overrides),
            Err(ConfigError::OutOfRange {
                setting: "shards",
                value: 0,
                min: 1,
                max: 1_024,
            })
        );
    }

    fn from_file(name: &str) -> Result<ConfigOverrides, ConfigFileError> {
        ConfigOverrides::from_file(&Path::new("tests/data").join(name))
    }

    #[test]
    fn reads_settings_from_a_toml_file() {
        let overrides = from_file("config_valid.toml").unwrap();

        assert_eq!(
            overrides,
            ConfigOverrides {
                shards: Some(2),
                batch_size: Some(100),
                channel_capacity: Some(8),
                ..ConfigOverrides::default()
            }
        );
    }

    #[test]
    fn an_unknown_key_in_the_file_is_an_error() {
        let error = from_file("config_unknown_key.toml").unwrap_err();

        assert!(matches!(error, ConfigFileError::Parse { .. }));
        assert!(error.to_string().contains("unknown field `shard`"));
        assert!(error.to_string().contains("config_unknown_key.toml"));
    }

    #[test]
    fn a_file_that_is_not_toml_is_an_error() {
        let error = from_file("config_not_toml.toml").unwrap_err();

        assert!(matches!(error, ConfigFileError::Parse { .. }));
    }

    #[test]
    fn a_missing_file_is_an_error_naming_the_path() {
        let error = from_file("no_such_file.toml").unwrap_err();

        assert!(matches!(error, ConfigFileError::Read { .. }));
        assert!(error.to_string().contains("no_such_file.toml"));
    }

    #[test]
    fn values_from_a_file_are_validated_like_any_other() {
        let overrides = from_file("config_out_of_range.toml").unwrap();

        assert!(Config::from_overrides(&overrides).is_err());
    }

    #[test]
    fn given_settings_win_over_the_file_and_the_file_wins_over_defaults() {
        let file = from_file("config_valid.toml").unwrap();
        let given = parse(&["--shards", "8"]);

        let config = Config::from_overrides(&given.over(file)).unwrap();

        assert_eq!(config.shards, 8);
        assert_eq!(config.batch_size, 100);
        assert_eq!(config.worker_threads, Config::default().worker_threads);
    }

    #[test]
    fn the_example_file_sets_every_setting_to_its_default() {
        let defaults = Config::default();
        let overrides = ConfigOverrides::from_file(Path::new("payments.example.toml")).unwrap();

        assert_eq!(
            overrides,
            ConfigOverrides {
                shards: Some(defaults.shards),
                worker_threads: Some(defaults.worker_threads),
                batch_size: Some(defaults.batch_size),
                channel_capacity: Some(defaults.channel_capacity),
                max_tracked_transactions: Some(defaults.max_tracked_transactions),
                preallocate_tracked_transactions: Some(defaults.preallocate_tracked_transactions),
                preallocate_maps_size: Some(defaults.preallocate_maps_size),
                capacity_warning_percent: Some(defaults.capacity_warning_percent),
                preallocate_accounts: Some(defaults.preallocate_accounts),
            }
        );
        assert_eq!(Config::from_overrides(&overrides), Ok(defaults));
    }

    #[test]
    fn a_value_that_is_not_a_number_is_a_usage_error() {
        let result = TestCli::try_parse_from(["test", "--shards", "many"]);

        assert!(result.is_err());
    }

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
        assert_eq!(config.channel_capacity, 64);
        assert_eq!(config.max_tracked_transactions, 50_000_000);
        assert_eq!(config.preallocate_tracked_transactions, 50_000_000);
        assert_eq!(config.preallocate_maps_size, 29_360_128);
        assert_eq!(config.capacity_warning_percent, 80);
        assert_eq!(config.preallocate_accounts, 65_536);
        assert_eq!(config.worker_threads, 4);
    }

    #[test]
    fn accepts_the_bounds_themselves() {
        let lowest = Config {
            shards: 1,
            worker_threads: 1,
            batch_size: 1,
            channel_capacity: 1,
            max_tracked_transactions: 1,
            preallocate_tracked_transactions: 0,
            preallocate_maps_size: 0,
            capacity_warning_percent: 1,
            preallocate_accounts: 0,
        };
        let highest = Config {
            shards: 1_024,
            worker_threads: 256,
            batch_size: 1_000_000,
            channel_capacity: 1_024,
            max_tracked_transactions: u32::MAX as u64,
            preallocate_tracked_transactions: u32::MAX as u64,
            preallocate_maps_size: u32::MAX as u64,
            capacity_warning_percent: 94,
            preallocate_accounts: 65_536,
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
    fn preallocation_can_be_turned_off_with_zero() {
        let config = Config {
            preallocate_tracked_transactions: 0,
            preallocate_maps_size: 0,
            ..Config::default()
        };

        assert!(config.validate().is_ok());
    }

    #[test]
    fn preallocation_cannot_exceed_the_tracked_transaction_limit() {
        let config = Config {
            max_tracked_transactions: 1_000,
            preallocate_tracked_transactions: 1_000,
            preallocate_maps_size: 1_001,
            ..Config::default()
        };

        assert_eq!(
            config.validate(),
            Err(ConfigError::OutOfRange {
                setting: "preallocate_maps_size",
                value: 1_001,
                min: 0,
                max: 1_000,
            })
        );
    }

    #[test]
    fn default_maps_size_is_a_whole_table_step_for_four_shards() {
        let per_shard = Config::default().preallocate_maps_size / 4;

        assert_eq!(per_shard, 7 * (1 << 20));
        assert_eq!(per_shard * 8 / 7, 1 << 23);
    }

    #[test]
    fn the_warning_percent_must_leave_room_for_the_95_percent_warning() {
        for percent in [0, 95, 100] {
            let config = Config {
                capacity_warning_percent: percent,
                ..Config::default()
            };

            assert!(config.validate().is_err(), "{percent} should be rejected");
        }
    }

    #[test]
    fn there_cannot_be_more_accounts_than_client_ids() {
        let config = Config {
            preallocate_accounts: 65_537,
            ..Config::default()
        };

        assert_eq!(
            config.validate(),
            Err(ConfigError::OutOfRange {
                setting: "preallocate_accounts",
                value: 65_537,
                min: 0,
                max: 65_536,
            })
        );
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

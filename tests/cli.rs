use std::fs;
use std::process::{Command, Output};

const SETTINGS: [&str; 10] = [
    "PAYMENTS_PREALLOCATE_ACCOUNTS",
    "PAYMENTS_CAPACITY_WARNING_PERCENT",
    "PAYMENTS_CONFIG",
    "PAYMENTS_SHARDS",
    "PAYMENTS_WORKER_THREADS",
    "PAYMENTS_BATCH_SIZE",
    "PAYMENTS_CHANNEL_CAPACITY",
    "PAYMENTS_MAX_TRACKED_TRANSACTIONS",
    "PAYMENTS_PREALLOCATE_TRACKED_TRANSACTIONS",
    "PAYMENTS_PREALLOCATE_MAPS_SIZE",
];

fn run(file: &str) -> Output {
    run_with(file, &[], &[])
}

/// Runs the binary on a sample file with extra arguments and environment
/// variables, after clearing every setting the machine might have defined.
fn run_with(file: &str, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_payments-engine"));
    for name in SETTINGS {
        command.env_remove(name);
    }
    command
        .arg(format!("tests/data/{file}"))
        .args(args)
        .envs(envs.iter().copied())
        .output()
        .expect("binary runs")
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn sorted_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    lines.sort();
    lines
}

#[test]
fn basic_example_matches_expected_output() {
    let output = run("basic.csv");
    let expected = fs::read_to_string("tests/data/basic.expected.csv").unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
}

#[test]
fn dispute_holds_funds_and_rejected_disputes_are_warned_about() {
    let output = run("dispute.csv");
    let expected = fs::read_to_string("tests/data/dispute.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=5 client=2 tx=2"));
    assert!(stderr.contains("record=6 client=1 tx=99"));
    assert!(stderr.contains("does not exist"));
    assert!(stderr.contains("processed=4 skipped=2"));
}

#[test]
fn resolve_releases_funds_and_invalid_resolves_are_warned_about() {
    let output = run("resolve.csv");
    let expected = fs::read_to_string("tests/data/resolve.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=6 client=1 tx=1"));
    assert!(stderr.contains("not under dispute"));
    assert!(stderr.contains("record=7 client=2 tx=1"));
    assert!(stderr.contains("record=8 client=1 tx=99"));
    assert!(stderr.contains("processed=5 skipped=3"));
}

#[test]
fn chargeback_removes_funds_locks_the_account_and_invalid_ones_are_warned_about() {
    let output = run("chargeback.csv");
    let expected = fs::read_to_string("tests/data/chargeback.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=7 client=1 tx=1"));
    assert!(stderr.contains("record=8 client=2 tx=1"));
    assert!(stderr.contains("does not exist"));
    assert!(stderr.contains("record=9 client=1 tx=99"));
    assert!(stderr.contains("account is locked"));
    assert!(stderr.contains("processed=6 skipped=3"));
}

#[test]
fn locked_account_rejects_every_transaction_with_warnings() {
    let output = run("locked.csv");
    let expected = fs::read_to_string("tests/data/locked.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=5 client=1 tx=3"));
    assert!(stderr.contains("record=6 client=1 tx=4"));
    assert!(stderr.contains("record=7 client=1 tx=2"));
    assert!(stderr.contains("account is locked"));
    assert!(stderr.contains("processed=5 skipped=3"));
}

#[test]
fn deposit_that_would_overflow_the_total_is_rejected_and_the_report_is_complete() {
    let output = run("overflow.csv");
    let expected = fs::read_to_string("tests/data/overflow.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=3 client=1 tx=2"));
    assert!(stderr.contains("balance overflow"));
    assert!(stderr.contains("processed=3 skipped=1"));
}

#[test]
fn repeated_transaction_ids_are_rejected_with_warnings() {
    let output = run("duplicates.csv");
    let expected = fs::read_to_string("tests/data/duplicates.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    for record in 3..=5 {
        assert!(stderr.contains(&format!("record={record}")));
    }
    assert!(stderr.contains("transaction id is already in use"));
    assert!(stderr.contains("processed=2 skipped=3"));
}

#[test]
fn zero_amounts_are_rejected_and_create_no_account() {
    let output = run("zero.csv");
    let expected = fs::read_to_string("tests/data/zero.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    for record in [1, 3, 4] {
        assert!(stderr.contains(&format!("record={record}")));
    }
    assert!(stderr.contains("amount must be greater than zero"));
    assert!(stderr.contains("processed=2 skipped=3"));
}

#[test]
fn amount_on_a_dispute_style_row_is_ignored_with_a_warning() {
    let output = run("amount_on_dispute.csv");
    let expected = fs::read_to_string("tests/data/amount_on_dispute.expected.csv").unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=2 client=1 tx=1 amount=99.0000"));
    assert!(stderr.contains("record=3 client=1 tx=1 amount=5.0000"));
    assert!(stderr.contains("ignoring amount"));
    assert!(stderr.contains("processed=3 skipped=0"));
}

#[test]
fn file_without_a_header_fails_instead_of_losing_its_first_row() {
    let output = run("no_header.csv");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("missing or unexpected header")
    );
}

#[test]
fn bad_rows_are_warned_about_and_valid_rows_still_processed() {
    let output = run("bad_rows.csv");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&stdout),
        sorted_lines("client,available,held,total,locked\n1,3.0000,0.0000,3.0000,false\n")
    );
    for record in 2..=5 {
        assert!(
            stderr.contains(&format!("record={record}")),
            "missing warning for record {record}: {stderr}"
        );
    }
    assert!(stderr.contains("processed=2 skipped=4"));
}

#[test]
fn missing_argument_prints_usage_and_fails() {
    let output = Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .to_lowercase()
            .contains("usage")
    );
}

#[test]
fn unreadable_file_fails_with_error() {
    let output = run("does_not_exist.csv");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("failed to open tests/data/does_not_exist.csv"));
    assert!(stderr.contains("No such file or directory"));
}

#[test]
fn help_lists_the_input_argument_and_succeeds() {
    let output = Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .arg("--help")
        .output()
        .unwrap();

    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("<INPUT>")
    );
}

#[test]
fn extra_argument_fails_with_usage_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .args(["tests/data/basic.csv", "extra.csv"])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn startup_logs_the_default_configuration() {
    let output = run("basic.csv");

    let stderr = stderr_of(&output);
    assert!(output.status.success());
    assert!(stderr.contains("configuration"));
    assert!(stderr.contains("shards: 4"));
    assert!(stderr.contains("batch_size: 4096"));
}

#[test]
fn a_setting_can_come_from_the_environment() {
    let output = run_with("basic.csv", &[], &[("PAYMENTS_SHARDS", "8")]);

    assert!(output.status.success());
    assert!(stderr_of(&output).contains("shards: 8"));
}

#[test]
fn a_flag_wins_over_the_environment() {
    let output = run_with("basic.csv", &["--shards", "2"], &[("PAYMENTS_SHARDS", "8")]);

    assert!(output.status.success());
    assert!(stderr_of(&output).contains("shards: 2"));
}

#[test]
fn an_out_of_range_setting_stops_the_run_with_a_usage_error() {
    let output = run_with("basic.csv", &[], &[("PAYMENTS_SHARDS", "0")]);

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(stderr_of(&output).contains("shards must be between 1 and 1024, got 0"));
}

#[test]
fn a_setting_that_is_not_a_number_stops_the_run() {
    let output = run_with("basic.csv", &["--batch-size", "lots"], &[]);

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn settings_can_come_from_a_toml_file() {
    let output = run_with(
        "basic.csv",
        &["--config", "tests/data/config_valid.toml"],
        &[],
    );

    let stderr = stderr_of(&output);
    assert!(output.status.success());
    assert!(stderr.contains("shards: 2"));
    assert!(stderr.contains("batch_size: 100"));
    assert!(stderr.contains("worker_threads: 4"));
}

#[test]
fn the_file_path_can_come_from_the_environment() {
    let output = run_with(
        "basic.csv",
        &[],
        &[("PAYMENTS_CONFIG", "tests/data/config_valid.toml")],
    );

    assert!(output.status.success());
    assert!(stderr_of(&output).contains("shards: 2"));
}

#[test]
fn environment_and_flags_win_over_the_file() {
    let from_environment = run_with(
        "basic.csv",
        &["--config", "tests/data/config_valid.toml"],
        &[("PAYMENTS_SHARDS", "8")],
    );
    let from_flag = run_with(
        "basic.csv",
        &["--config", "tests/data/config_valid.toml", "--shards", "16"],
        &[("PAYMENTS_SHARDS", "8")],
    );

    assert!(stderr_of(&from_environment).contains("shards: 8"));
    assert!(stderr_of(&from_flag).contains("shards: 16"));
}

#[test]
fn an_unknown_key_in_the_file_stops_the_run() {
    let output = run_with(
        "basic.csv",
        &["--config", "tests/data/config_unknown_key.toml"],
        &[],
    );

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(stderr_of(&output).contains("unknown field `shard`"));
}

#[test]
fn a_missing_file_stops_the_run_instead_of_using_defaults() {
    let output = run_with("basic.csv", &["--config", "tests/data/nope.toml"], &[]);

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(stderr_of(&output).contains("nope.toml"));
}

#[test]
fn an_out_of_range_value_in_the_file_stops_the_run() {
    let output = run_with(
        "basic.csv",
        &["--config", "tests/data/config_out_of_range.toml"],
        &[],
    );

    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("shards must be between 1 and 1024, got 0"));
}

/// Arguments that keep the memory reservations within a tiny limit.
const NO_RESERVATION: [&str; 4] = [
    "--preallocate-tracked-transactions",
    "0",
    "--preallocate-maps-size",
    "0",
];

#[test]
fn running_out_of_room_for_ids_fails_loudly_with_no_output() {
    let mut args = vec!["--max-tracked-transactions", "2"];
    args.extend(NO_RESERVATION);

    let output = run_with("basic.csv", &args, &[]);

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = stderr_of(&output);
    assert!(stderr.contains("capacity exceeded"));
    assert!(stderr.contains("max_tracked_transactions"));
}

#[test]
fn filling_up_logs_a_warning_before_the_limit_is_reached() {
    let mut args = vec![
        "--max-tracked-transactions",
        "5",
        "--capacity-warning-percent",
        "60",
    ];
    args.extend(NO_RESERVATION);

    let output = run_with("basic.csv", &args, &[]);

    let stderr = stderr_of(&output);
    assert!(output.status.success());
    assert!(stderr.contains("reached the warning level"));
    assert!(stderr.contains("reached 95% of the limit"));
}

#[test]
fn a_preallocation_above_the_limit_is_a_usage_error_naming_the_setting() {
    let output = run_with("basic.csv", &["--max-tracked-transactions", "2"], &[]);

    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr_of(&output).contains("preallocate_tracked_transactions must be between 0 and 2")
    );
}

#[test]
fn with_one_shard_a_dispute_for_another_clients_transaction_says_so() {
    let output = run_with("dispute.csv", &["--shards", "1"], &[]);

    let stderr = stderr_of(&output);
    assert!(output.status.success());
    assert!(stderr.contains("record=5 client=2 tx=2"));
    assert!(stderr.contains("belongs to another client"));
}

#[test]
fn with_several_shards_the_same_dispute_is_rejected_without_changing_the_accounts() {
    let output = run_with("dispute.csv", &["--shards", "4"], &[]);
    let expected = fs::read_to_string("tests/data/dispute.expected.csv").unwrap();
    let stderr = stderr_of(&output);

    assert!(output.status.success());
    assert_eq!(
        sorted_lines(&String::from_utf8(output.stdout).unwrap()),
        sorted_lines(&expected)
    );
    assert!(stderr.contains("record=5 client=2 tx=2"));
}

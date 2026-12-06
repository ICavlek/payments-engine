# payments-engine

A toy payments engine. It reads a stream of transactions from a CSV file,
applies them to client accounts and writes the final state of every account
as CSV to stdout.

```sh
cargo run --release -- transactions.csv > accounts.csv
```

Warnings and the final summary go to **stderr**, so stdout always carries
only the CSV.

## Status

Work in progress, built in small commits.

| Feature | Status |
|---|---|
| Deposit | done |
| Withdrawal (fails without changing state if funds are insufficient) | done |
| Dispute | done |
| Resolve | done |
| Chargeback (locks the account) | done |
| Locked account rejects every transaction | done |
| Duplicate transaction IDs across deposits and withdrawals | done |
| `--workers`, `--batch-size`, `--channel-capacity` (see [Configuration](#configuration-planned)) | planned |
| Benchmarks, single vs. multi-threaded (see [Benchmarks](#benchmarks-planned)) | planned |

Rows that cannot be applied are reported as warnings and skipped. They are
never dropped silently.

## Input and output

Input columns: `type, client, tx, amount`. Whitespace around fields is
accepted, and `dispute`, `resolve` and `chargeback` rows may omit the amount.
The first line must be a header naming all four columns (in any order). A file
without one is refused before anything is processed, because its first
transaction would otherwise be read as the header and lost. An empty file
produces a header-only output.

Output columns: `client, available, held, total, locked`. Amounts are printed
with exactly four decimals and rows are sorted by client ID, which makes the
output deterministic.

```
client,available,held,total,locked
1,1.5000,0.0000,1.5000,false
2,2.0000,0.0000,2.0000,false
```

## Design

```
transactions.csv --> reader --> engine --> writer --> stdout (accounts CSV)
                        |          |
                        +----------+--> stderr (warnings and summary)
```

- **`Amount`** (`src/amount.rs`): money is an integer count of 1/10,000 units
  in an `i64`. No floating point is used anywhere. Parsing accepts up to four
  decimals and rejects negatives, junk and overflow. Arithmetic is checked.
- **`Account`** (`src/account.rs`): holds `available`, `held` and `locked`.
  `total` is derived, so it cannot drift from `available + held`. Operations
  that fail leave the account unchanged.
- **`Engine`** (`src/engine.rs`): one `Account` per client, created by the
  first successful deposit. It also remembers every deposit (client, amount and
  whether it is disputed) so later disputes can find it, and the ID of every
  accepted deposit or withdrawal to reject repeats. `process` returns a typed
  `EngineError` for every rejected transaction.
- **Reader** (`src/transaction.rs`): streams one CSV record at a time, so
  memory does not depend on the input size.
- **Runner** (`src/runner.rs`): connects the reader to the engine, logs a
  warning for every skipped row and returns processed and skipped counts.
- **Output** (`src/output.rs`): writes the accounts as CSV to any `Write`.
- **`main`** (`src/main.rs`): parses the command line (`clap`), starts logging
  (`tracing`) and wires the pieces together. `src/error.rs` holds `AppError`.

Types carry the invariants. `Amount` is a fixed-point number whose parser
rejects negative input (a balance can still go negative after a dispute, see
below), `ClientId` and `TxId` are `u16` and `u32`, and the engine and the
account only change state through methods that check for overflow and
insufficient funds and leave everything unchanged when they fail.

Dependencies are common crates: `csv` and `serde` for input, `thiserror` and
`anyhow` for errors, `clap` for arguments and `tracing` for logging.

### Errors and logging

- Library errors are typed (`thiserror`). `AppError` covers failures that stop
  a run (I/O, CSV, account arithmetic). `main` uses `anyhow` for context.
- A row that cannot be parsed, or that the engine rejects, is logged as a
  `WARN` with its record number (and client and tx when known), counted, and
  skipped. The run continues.
- Logging uses `tracing` and goes to stderr. `RUST_LOG` controls the level and
  defaults to `info`.
- Exit codes: `0` when the file was processed, even if some rows were skipped;
  `1` for a fatal error such as an unreadable file or a missing header; `2` for
  a usage error.

## Assumptions

- Amounts have at most four decimals. A value with more is rejected, not
  rounded, because silently changing money is worse than skipping a row.
- The amount of a deposit or withdrawal must be greater than zero. A zero
  amount is rejected with a warning, so an empty row can never create an
  account.
- Dispute, resolve and chargeback rows refer to an earlier deposit and carry
  no amount. If one has an amount anyway, it is ignored with a warning, and the
  row is applied to the deposit's own amount.
- The largest representable amount is about 922,337,203,685,477.5807 (the
  limit of an `i64` in 1/10,000 units). A deposit that would overflow
  `available` or the account's `total` is rejected with a warning, so every
  account can always be written to the output.
- A deposit or withdrawal without an amount, or with a negative amount, is
  rejected with a warning.
- Transaction type names are lowercase, as in the specification. Any other
  spelling is an unknown type and the row is skipped with a warning.
- Transactions appear in chronological order in the file.
- A client's account is created by the first successful deposit. A rejected
  row, such as a withdrawal for an unknown client, creates nothing.
- A skipped row never affects any account.

Dispute and account-state assumptions:

- Only deposits can be disputed. Withdrawals are not remembered, so a dispute
  that names one is rejected as an unknown transaction.
- A dispute must come from the client that owns the transaction; otherwise it
  is rejected and no account is created or changed.
- A dispute that references an unknown transaction, or one that is already
  disputed, is rejected with a warning.
- If part of a deposit was withdrawn before the dispute, the full deposit is
  still held and `available` becomes negative (the total stays correct). This
  is how a bank treats it: the client owes the money if the dispute is lost.
- A resolve releases the held funds and returns the deposit to its normal
  state. A resolve on a transaction that is unknown, belongs to another
  client or is not under dispute is rejected with a warning.
- A chargeback removes the held funds, so `held` and `total` both drop by the
  disputed amount, and locks the account. It only applies to a deposit that is
  currently under dispute; otherwise it is rejected with a warning and the
  account is not locked. A charged-back deposit is final: the engine forgets
  it, and since the account is now locked, nothing more can be applied to it.
- Because a resolved deposit is back in its normal state, it can be disputed
  again. The spec does not say a resolve is final, so this is allowed.
- Transaction IDs are unique across deposits and withdrawals. A row that
  reuses the ID of an accepted deposit or withdrawal is rejected with a
  warning. This protects against a partner resending a row, which would
  otherwise debit a client twice. A rejected row does not use up its ID.
- A locked account is frozen: every later row for it, whatever its type, is
  rejected with a warning and changes nothing. The spec only says the account
  is frozen, so this is an interpretation: a freeze means nothing moves until
  someone intervenes from outside. Funds that were under dispute on another
  deposit at the moment of the chargeback therefore stay held.

## Open decisions to confirm

The specification leaves these points open. Each one is a choice we made, and
each could change the output. A decision stays **open** until the right side
confirms it. The full reasoning is in [Assumptions](#assumptions).

- **Provider**: whoever sends us the CSV (the payment partner).
- **Consumer**: whoever reads our output (accounting, risk, the next service).

| ID | Situation | Spec says | Our decision | Impact if wrong | Confirm with | Status |
|----|-----------|-----------|--------------|-----------------|--------------|--------|
| D1 | Row for a locked account | "Frozen" only | Every later row is rejected with a warning | Rows the consumer expects to apply are skipped | Consumer (risk) | open |
| D2 | Dispute names a withdrawal | "A transaction" | Only deposits can be disputed | A disputed withdrawal is ignored | Provider | open |
| D3 | Repeated transaction ID | "Globally unique" | The repeat is rejected, even across deposits and withdrawals | A valid row that reuses an ID is lost | Provider | open |
| D4 | Zero amount | Silent | Rejected, so it creates no account | A zero row the provider expects to count is skipped | Provider | open |
| D5 | Withdrawal for an unknown client | "Create a new record" | Rejected as "client has no account", and no account is created. A withdrawal takes money out of an account that does not exist, which usually means the feed is incomplete or out of order | An empty row is missing from the output | Consumer | open |
| D6 | Dispute after a partial withdrawal | Silent | The full deposit is held, so `available` may go negative | Balances differ from the consumer's model | Consumer (accounting) | open |
| D7 | Dispute after a resolve | Silent | Allowed again | A second dispute is applied where it may not be wanted | Provider | open |
| D8 | Amount on a dispute, resolve or chargeback row | "Does not specify an amount" | Ignored with a warning; the deposit's amount is used | The provider meant a partial amount that is not applied | Provider | open |
| D9 | More than four decimals | "Up to four" | Rejected, not rounded | A row the provider considers valid is skipped | Provider | open |
| D10 | Balance beyond the `i64` range (about 922 trillion) | Silent | The deposit is rejected with a warning | A very large deposit is refused | Consumer | open |
| D11 | Row that cannot be parsed | Assumed valid | Warned, counted and skipped; the run continues and exits 0 | Operators miss a failing run if they only check the exit code | Consumer (operations) | open |

Each decision is covered by a test, so changing one means changing the test too:

| ID | Tests |
|----|-------|
| D1 | `engine::locked_account_rejects_every_kind_of_transaction`, CLI `locked_account_rejects_every_transaction_with_warnings` |
| D2 | `engine::withdrawals_cannot_be_disputed` |
| D3 | `engine::withdrawal_cannot_reuse_a_deposit_id`, `engine::deposit_cannot_reuse_a_withdrawal_id`, CLI `repeated_transaction_ids_are_rejected_with_warnings` |
| D4 | `engine::zero_deposit_is_rejected_and_creates_no_account`, CLI `zero_amounts_are_rejected_and_create_no_account` |
| D5 | `engine::withdrawal_for_an_unknown_client_is_rejected_and_creates_no_account` |
| D6 | `engine::dispute_after_partial_withdrawal_makes_available_negative` |
| D7 | `engine::deposit_can_be_disputed_again_after_a_resolve` |
| D8 | `engine::dispute_uses_the_deposit_amount_not_the_row_amount`, CLI `amount_on_a_dispute_style_row_is_ignored_with_a_warning` |
| D9 | `amount::rejects_more_than_four_decimals` |
| D10 | `account::deposit_that_would_overflow_total_is_rejected`, CLI `deposit_that_would_overflow_the_total_is_rejected_and_the_report_is_complete` |
| D11 | `runner::warns_about_unparsable_and_rejected_rows_and_continues`, CLI `bad_rows_are_warned_about_and_valid_rows_still_processed` |

When a decision is confirmed, change its status to `confirmed (who, date)`. If
it changes, update the code, the test and this table together.

## Testing

```sh
cargo test
cargo clippy --all-targets
cargo fmt --check
```

- Unit tests cover parsing and formatting of amounts, account arithmetic,
  engine behaviour, the CSV reader, the output writer and the runner,
  including that warnings are emitted.
- Integration tests in `tests/cli.rs` run the real binary against sample files
  in `tests/data/`, each with its expected output where there is one: the
  example from the specification, bad rows, and one file per rule (dispute,
  resolve, chargeback, locked account, repeated IDs, zero amounts, amount on a
  dispute row, overflow). They also cover a missing argument, an extra
  argument, an unreadable file and `--help`.

## Limits

- **Memory.** Streaming keeps the input out of memory, and only the accounts
  are held. The account map is bounded by the number of clients, at most
  65,536. The engine also stores every deposit so a dispute can find it by
  transaction ID, and a set of every accepted transaction ID to detect
  repeats. Both grow with the number of transactions, up to the `u32` ID space
  (a few bytes per ID plus hash-table overhead), and cannot be capped without
  breaking disputes or duplicate detection.
- **Single-threaded.** Rows are processed one at a time, in file order. This is
  the baseline, and it is deliberately the simplest correct version.
- **Output size.** At most 65,536 rows (about 5 MB in the worst case), written
  once at the end.
- **No persistence.** State lives in memory for the length of one run.

## Configuration (planned)

Everything below is **planned**; today the program takes only the input path.
The tunable knobs control how much work is in flight, so they can be adjusted
to the machine. Every flag has a default, so
`cargo run -- transactions.csv > accounts.csv` always works without options.

| Flag | Default (proposed) | What it controls |
|---|---|---|
| `--workers N` | `1` | Number of engines. `1` runs the plain sequential path (the only one available until phase 2). Higher values shard clients across N workers. |
| `--batch-size N` | `4096` | Rows per batch sent to a worker. Larger batches reduce channel overhead but increase latency and memory. |
| `--channel-capacity N` | `4` | Batches buffered per worker. When a channel is full the reader blocks, which gives backpressure. |

Zero or absurd values are rejected at startup with a clear error.

In-flight memory is bounded and can be calculated up front:

```
workers x channel_capacity x batch_size x size_of::<Transaction>()
```

With the defaults and 8 workers that is about 3 MB (a `Transaction` is roughly
24 bytes; to be measured).

**What is not configurable.** The deposit map used to resolve disputes grows
with the number of distinct deposits, not with a setting. It cannot be capped
without breaking correctness: if old deposits were evicted, a later dispute on
one of them would be ignored. Reaching a limit would have to fail loudly, never
evict silently. The real options are spilling it to an external store keyed by
transaction ID, or sharding across machines (see below).

## Benchmarks (planned)

A deterministic generator will produce inputs of a chosen size (for example
one million rows) and a Criterion harness will measure rows per second for each
worker count. Every benchmark first checks that its output equals the
sequential output, so a faster but wrong version is never reported.

Two scenarios will be measured and reported as they come out:

- **Pure in-memory.** Processing a row costs nanoseconds, so parsing and I/O
  dominate. Sharding may show little or no gain here, and can be slower on
  small inputs because of routing and channel overhead.
- **Simulated execution cost.** A configurable per-transaction delay standing
  in for a database or RPC call. This is where extra workers should scale
  close to linearly.

## Scaling: where this goes next

The engine owns all of its state and touches one client per transaction, so it
can be sharded by client with one caveat, described below. The plan, in
phases:

1. **Sequential engine** (this phase). Correctness first.
2. **Sharded engine.** One reader parses rows and buffers them per shard
   (`client % N`). Batches go over bounded channels (backpressure keeps memory
   flat) to N workers, each owning a plain `Engine` and its own maps, so no
   locks or concurrent maps are needed. Rows of one client always reach the
   same worker, in file order. Accounts are merged and written once at the end.
   Caveat: two checks are global today. The set of used transaction IDs and the
   "dispute belongs to the owning client" check both look across all clients.
   Per shard, a resend from the same client is still caught, because it lands
   on the same worker, but an ID reused by a different client, or a dispute for
   another client's transaction, would only be noticed if both clients happen
   to share a shard. Keeping those checks exact needs a shared structure (for
   example a set partitioned by transaction ID), or accepting the weaker
   guarantee and writing it down.
   Verification: for inputs that respect the specification's unique-ID rule, the
   sharded output must equal the sequential output for several worker counts. Benchmarks will compare one and many workers, both in memory
   and with a simulated per-transaction cost.
3. **Beyond a toy**, described here, not built:
   - Disputes that arrive before their transaction: park them in a pending
     store with a TTL and apply them when the transaction arrives.
   - Execution that calls out to databases and other services: asynchronous I/O
     and pipelining per shard, since latency dominates.
   - A durable, append-only event log, with balances rebuilt by replay.
   - Idempotent handling of retries, giving exactly-once effects.
   - Spilling the deposit map to an external store keyed by transaction ID.
   - Transfers between clients, which touch two shards and need coordination.
   - Many concurrent TCP streams: one reader per stream feeding the same shard
     channels, with ordering guaranteed only within a stream.

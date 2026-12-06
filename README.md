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

All five transaction types (deposit, withdrawal, dispute, resolve and
chargeback) are implemented and tested, together with locked accounts and
transaction ID checks. Configuration flags, benchmarks and a sharded engine are
planned; see the [Roadmap](#roadmap).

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
[Behaviour](#behaviour)), `ClientId` and `TxId` are `u16` and `u32`, and the engine and the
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

## Behaviour

Where the specification is silent, the rules below are our choices. The ones
most likely to matter are listed again in
[Open decisions to confirm](#open-decisions-to-confirm).

**Accounts and amounts**
- An account is created by the first successful deposit. A rejected row never
  creates or changes an account.
- A deposit or withdrawal needs an amount above zero, with at most four
  decimals. Zero, negative and over-precise amounts are rejected, never
  rounded.
- The largest amount is about 922,337,203,685,477.5807. A deposit that would
  overflow `available` or `total` is rejected, so every account can always be
  written to the output.
- Type names are lowercase, as in the specification. Rows are assumed to be in
  chronological order.
- Transaction IDs are unique across deposits and withdrawals. A repeated ID is
  rejected, which protects against a partner resending a row. A rejected row
  does not use up its ID.

**Deposit and withdrawal**
- A deposit adds to `available` and `total` and is remembered so it can be
  disputed.
- A withdrawal needs enough `available` funds, otherwise it fails and changes
  nothing. A withdrawal for a client with no account is rejected as "client has
  no account".

**Dispute, resolve and chargeback**
- They refer to an earlier deposit by ID and carry no amount. If one has an
  amount anyway, it is ignored with a warning and the deposit's own amount is
  used.
- Only deposits can be disputed, and only by the client that owns them. An
  unknown transaction or another client's transaction is rejected, and no
  account is created.
- A dispute holds the full deposit: `available` falls and `held` rises, and
  `total` is unchanged. If part of the deposit was already withdrawn,
  `available` becomes negative: the client owes the money if the dispute is
  lost.
- A resolve releases the held funds and returns the deposit to its normal state,
  so it can be disputed again. It needs the deposit to be under dispute.
- A chargeback needs the deposit to be under dispute. It removes the held
  funds (`held` and `total` both fall), locks the account and forgets the
  deposit. Otherwise it is rejected and the account is not locked.

**Locked accounts**
- A locked account is frozen: every later row for it, of any type, is rejected
  with a warning and changes nothing. Funds that were under dispute on another
  deposit at the time of the chargeback stay held.

## Open decisions to confirm

The specification leaves these points open, and each could change the output.
A decision stays **open** until the right side confirms it. **Provider** is the
partner who sends us the CSV; **Consumer** is whoever reads our output
(accounting, risk, the next service).

| ID | Situation and our choice | Risk if wrong | Ask | Status |
|----|--------------------------|---------------|-----|--------|
| D1 | Locked account: every later row is rejected | Rows the consumer expects are skipped | Consumer (risk) | open |
| D2 | Dispute names a withdrawal: rejected, only deposits can be disputed | A disputed withdrawal is ignored | Provider | open |
| D3 | Repeated transaction ID: rejected, even across deposits and withdrawals | A valid row that reuses an ID is lost | Provider | open |
| D4 | Zero amount: rejected, creates no account | A zero row the provider counts is skipped | Provider | open |
| D5 | Withdrawal for an unknown client: rejected, no account created (the spec says "create a new record") | An empty row is missing from the output | Consumer | open |
| D6 | Dispute after a partial withdrawal: full deposit held, `available` may go negative | Balances differ from the consumer's model | Consumer (accounting) | open |
| D7 | Dispute after a resolve: allowed again | A second dispute is applied where it is not wanted | Provider | open |
| D8 | Amount on a dispute, resolve or chargeback row: ignored with a warning | The provider meant a partial amount | Provider | open |
| D9 | More than four decimals: rejected, not rounded | A row the provider considers valid is skipped | Provider | open |
| D10 | Balance beyond about 922 trillion: the deposit is rejected | A very large deposit is refused | Consumer | open |
| D11 | Row that cannot be parsed: warned and skipped, the run exits 0 | Operators miss a failing run | Consumer (operations) | open |

On D5: a withdrawal from an account that does not exist usually means the feed
is incomplete or out of order, so we reject it and warn instead of creating an
empty client.

When a decision is confirmed, set its status to `confirmed (who, date)`. If it
changes, update the code, its test and this table together.

## Testing

```sh
cargo test
cargo clippy --all-targets
cargo fmt --check
```

- Unit tests cover amounts, accounts, the engine, the CSV reader, the output
  writer and the runner, including that warnings are emitted.
- Integration tests in `tests/cli.rs` run the real binary against the sample
  files in `tests/data/`, each with its expected output where there is one:
  `basic` (the example from the specification), `dispute`, `resolve`,
  `chargeback`, `locked`, `duplicates`, `zero`, `amount_on_dispute`,
  `overflow`, `bad_rows` and `no_header`. They also cover a missing argument,
  an extra argument, an unreadable file and `--help`.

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

## Roadmap

Everything here is planned and not yet in the code.

### Configuration (planned)

Today the program takes only the input path. The tunable knobs control how much work is in flight, so they can be adjusted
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
transaction ID, or sharding across machines (see [Scaling](#scaling-where-this-goes-next)).

### Benchmarks (planned)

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

### Scaling: where this goes next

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

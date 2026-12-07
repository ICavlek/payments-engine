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
chargeback) are implemented and tested, together with locked accounts,
transaction ID checks and a validated configuration (flags, environment
variables and an optional TOML file). Rows are processed by a sharded pipeline,
one engine per shard, which is the default. A plain sequential loop is kept as
the reference the sharded run is tested against. Benchmarks and the scaling
items in the [Roadmap](#roadmap) are not built.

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
                              transactions.csv
                                     |
                                     v
        +---------------------------------------------------------+
        | READER   (the main thread, inside block_on)             |
        |   header check                                          |
        |   parse one row at a time (csv)                         |
        |   ID registry: one HashSet, in file order, with limit   |--> stderr
        |   shard = hash(client) % shards                         |   (warnings,
        +---------------------------------------------------------+    summary)
             |             |             |             |
             | send(row).await, one bounded channel per shard
             v             v             v             v
        +---------+   +---------+   +---------+   +---------+
        |channel 0|   |channel 1|   |channel 2|   |channel 3|   a full channel
        |  rows   |   |  rows   |   |  rows   |   |  rows   |   makes the reader
        +----+----+   +----+----+   +----+----+   +----+----+   wait
             |             |             |             |
             | recv_many: up to batch_size waiting rows per wake-up
             v             v             v             v
        +---------+   +---------+   +---------+   +---------+
        | SHARD 0 |   | SHARD 1 |   | SHARD 2 |   | SHARD 3 |   one task each,
        | Engine  |   | Engine  |   | Engine  |   | Engine  |   on the worker
        | accounts|   | accounts|   | accounts|   | accounts|   threads; rows are
        | deposits|   | deposits|   | deposits|   | deposits|   applied one by one
        +----+----+   +----+----+   +----+----+   +----+----+
             |             |             |             |
             | the channels close when the input ends:
             | each shard returns its Engine and its counts
             v             v             v             v
        +---------------------------------------------------------+
        | MERGE    join the tasks, collect every account,         |
        |          add up the counts, sort by client              |
        +---------------------------------------------------------+
                                     |
                                     v
        +---------------------------------------------------------+
        | WRITER   one CSV writer, once, at the end               |--> stdout
        +---------------------------------------------------------+
```

A client always maps to the same shard, through a deterministic hash, so its
rows reach that shard in file order and are applied in that order. The shards
share nothing, so there are no locks. Nothing is written until every shard has
finished, so a failure leaves no partial output.

```
src/
  main.rs       the binary: hands the command line to app
  cli.rs        arguments, and building the validated Config from them
  telemetry.rs  logging setup
  app.rs        build the runtime, run the pipeline, write the result
  lib.rs        the library below
  domain/       Amount, Account, Transaction: plain values, no dependencies
  input/        reader (CSV to transactions) and the ID registry
  engine.rs     the rules, one account per client
  pipeline/     wires input, engine and output together
    mod.rs      process_stream (sharded) and process_sequential (reference)
    route.rs    the reader: sends each row to the shard that owns its client
    shard.rs    shard_of and the shard task
    report.rs   Report and apply (one row applied to one engine)
  output.rs     accounts to CSV
  config.rs     settings, their validation and their layers
  error.rs      AppError
```

Dependencies point one way: `domain` depends on nothing in the crate, `input`,
`engine` and `output` depend on `domain`, and `pipeline` ties them together.
`main.rs`, `cli.rs`, `telemetry.rs` and `app.rs` form the binary on top of the
library, so the library holds no command-line or logging-setup code.

- **`Amount`** (`src/domain/amount.rs`): money is an integer count of 1/10,000 units
  in an `i64`. No floating point is used anywhere. Parsing accepts up to four
  decimals and rejects negatives, junk and overflow. Arithmetic is checked.
- **`Account`** (`src/domain/account.rs`): holds `available`, `held` and `locked`.
  `total` is derived, so it cannot drift from `available + held`. Operations
  that fail leave the account unchanged.
- **`Engine`** (`src/engine.rs`): one `Account` per client, created by the
  first successful deposit. It also remembers every deposit (client, amount and
  whether it is disputed) so later disputes can find it. `process` returns a
  typed `EngineError` for every rejected transaction. There is one engine per
  shard, and each owns its maps.
- **ID registry** (`src/input/ids.rs`): remembers the ID of every deposit and
  withdrawal and rejects a repeat. It sits next to the reader, which sees every
  row once, in file order, so the check is exact whatever the shard count. It
  has a limit, warns as it fills, and stops the run when it is full.
- **Reader** (`src/input/reader.rs`): streams one CSV record at a time, so
  memory does not depend on the input size.
- **Pipeline** (`src/pipeline/`): `process_stream` runs the sharded pipeline. It
  builds one engine and one bounded channel per shard, starts a task for each
  shard, runs the reader, and when the input ends joins the shards and merges
  their accounts. `route` is the reader: it parses each row, runs the ID check
  and sends the row to the shard that owns its client (`shard_of`, a
  deterministic hash), waiting when that shard's channel is full. `run_shard`
  is the shard task: it takes up to `batch_size` waiting rows at a time and
  applies them one by one with `apply`, which also counts the row and logs a
  warning for a rejected one. `process_sequential` is the plain loop, with one
  engine and no channels or tasks, kept as the reference the sharded run is
  tested against.
- **Output** (`src/output.rs`): writes the accounts as CSV to any `Write`.
- **The binary** (`src/main.rs`, `cli.rs`, `telemetry.rs`, `app.rs`): parses the
  command line (`clap`), starts logging (`tracing`), builds a multi-threaded
  `tokio` runtime with `worker_threads` threads, runs the pipeline and writes
  the result. `src/error.rs` holds `AppError`.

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
- A row with more than four fields is read with the extra fields ignored, so a
  decimal comma, as in `1,5`, is read as an extra column and the amount is `1`.
  A row with fewer fields is accepted only where the missing ones are not
  needed: a dispute, resolve or chargeback may omit the amount, a deposit or
  withdrawal may not.
- Transaction IDs are unique across deposits and withdrawals. A repeated ID is
  rejected, which protects against a partner resending a row. The first
  appearance of an ID consumes it, even if that row is itself rejected, because
  the specification says IDs are globally unique, so any second use is wrong.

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
  account is created. With several shards, a dispute that names another
  client's transaction goes to its own client's shard and is reported as an
  unknown transaction, not as belonging to another client. The accounts are the
  same either way, and with one shard the exact message appears.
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
| D3 | Repeated transaction ID: rejected, even across deposits and withdrawals, and the first use consumes the ID | A valid row that reuses an ID is lost | Provider | open |
| D4 | Zero amount: rejected, creates no account | A zero row the provider counts is skipped | Provider | open |
| D5 | Withdrawal for an unknown client: rejected, no account created (the spec says "create a new record") | An empty row is missing from the output | Consumer | open |
| D6 | Dispute after a partial withdrawal: full deposit held, `available` may go negative | Balances differ from the consumer's model | Consumer (accounting) | open |
| D7 | Dispute after a resolve: allowed again | A second dispute is applied where it is not wanted | Provider | open |
| D8 | Amount on a dispute, resolve or chargeback row: ignored with a warning | The provider meant a partial amount | Provider | open |
| D9 | More than four decimals: rejected, not rounded | A row the provider considers valid is skipped | Provider | open |
| D10 | Balance beyond about 922 trillion: the deposit is rejected | A very large deposit is refused | Consumer | open |
| D11 | Row that cannot be parsed: warned and skipped, the run exits 0 | Operators miss a failing run | Consumer (operations) | open |
| D12 | Row with more than four fields: the extra fields are ignored, so a decimal comma is read as an extra column | An amount is read smaller than meant | Provider | open |

On D5: a withdrawal from an account that does not exist usually means the feed
is incomplete or out of order, so we reject it and warn instead of creating an
empty client.

When a decision is confirmed, set its status to `confirmed (who, date)`. If it
changes, update the code, its test and this table together.

## Configuration

All tunable settings live in one validated `Config` (`src/config.rs`). Every
setting has a default, so `cargo run -- transactions.csv > accounts.csv` works
without any option. The effective configuration is logged once at startup.

| Setting | Default | Range | What it controls |
|---|---|---|---|
| `shards` | `4` | 1 to 1,024 | Partitions of clients. Each shard owns an engine and a bounded channel. One shard behaves like the sequential engine. |
| `worker_threads` | `4` | 1 to 256 | Threads that run the shard tasks. Separate from `shards`, so many shards can share few threads. |
| `batch_size` | `4096` | 1 to 1,000,000 | Most rows a shard takes from its channel and applies per wake-up. It never waits for this many to arrive. |
| `channel_capacity` | `64` | 1 to 1,024 | Batches' worth of rows queued per shard, that is `channel_capacity x batch_size` rows, before the reader has to wait. |
| `max_tracked_transactions` | `50,000,000` | 1 to 4,294,967,295 | Most transaction IDs the engines may remember in total. |
| `capacity_warning_percent` | `80` | 1 to 94 | Share of that limit at which a warning is logged. A louder one follows at 95%. |
| `preallocate_tracked_transactions` | `50,000,000` | 0 to the limit | IDs to reserve room for at startup. `0` turns it off. |
| `preallocate_maps_size` | `29,360,128` | 0 to the limit | Deposit records to reserve room for at startup, in total, split evenly between the shards. `0` turns it off. |
| `preallocate_accounts` | `65,536` | 0 to 65,536 | Accounts to reserve room for at startup, in each engine. `0` turns it off. |

Each setting has a flag, for example `--shards`, and an environment variable
with the prefix `PAYMENTS_` in upper case, for example `PAYMENTS_SHARDS`.

**Layers.** From lowest to highest priority: the defaults; an optional TOML file
given with `--config` (or `PAYMENTS_CONFIG`); environment variables; command-line
flags. There is no implicit lookup: without `--config` no file is read. A
Kubernetes `ConfigMap` fits as the file or as environment variables, and none of
these settings is a secret.

```toml
shards = 8
batch_size = 4096
max_tracked_transactions = 20000000
preallocate_maps_size = 0
```

A missing file, invalid TOML, an unknown key, or a value outside its range stops
the run before any row is read, with exit code 2 and a message naming the
problem, for example `shards must be between 1 and 1024, got 0`. Nothing falls
back to a default silently, so a typo or a wrong mount cannot go unnoticed.

**Memory in flight.** Each shard's channel holds `channel_capacity x batch_size`
rows, so the rows queued are bounded by
`shards x channel_capacity x batch_size`: about a million rows with the
defaults, a few tens of megabytes (an item is roughly 32 bytes; not measured).

**Capacity.** The ID registry remembers every transaction ID, and IDs are never
removed, because forgetting one would let a resend be applied twice. So usage
only rises, and it has a limit, `max_tracked_transactions`. At
`capacity_warning_percent` of it one warning is logged, and one error at 95%.
When a new ID would go beyond the limit, the run stops with exit code 1, a
message naming the limit and the setting to raise, and no output: a partial
result would look complete. A repeated ID does not count against the limit. The
deposit records are bounded by the same number, since every deposit has an ID,
and the accounts by the 65,536 possible client IDs. Nothing is ever evicted;
the safe forms of eviction are described under
[Beyond a toy](#beyond-a-toy-what-real-services-change).

**Reserving memory up front.** At startup the ID registry reserves
`preallocate_tracked_transactions` IDs, and each engine reserves its share of
`preallocate_maps_size` deposit records and `preallocate_accounts` accounts.
There are two reasons. A machine without the memory fails at startup, not hours
into a run. And the tables never have to double, which briefly needs both the
old and the new table. The maps default, 29,360,128, is 7/8 of 2^25 slots, so
each of 4 shards gets 7,340,032, a whole power-of-two table with no rounding
waste.

The reservation has a measured cost. Rows land at random places in a table, so a
run touches nearly every page and the reserved memory becomes resident. With the
defaults a run of a million rows holds about 1.2 GB, against about 80 MB with the
reservations off, and even a run of five rows holds about 105 MB. The defaults
are chosen for a deployment that would grow to that size anyway. For small runs,
set the three reservations to `0`.

## Testing

```sh
cargo test
cargo clippy --all-targets
cargo fmt --check
```

- Unit tests cover amounts, accounts, the engine, the CSV reader, the ID
  registry, the configuration and its layers, the output writer and the
  pipeline, including that warnings are emitted.
- The pipeline tests run the same mixed input through the sequential loop and the
  sharded pipeline, for 1, 2, 3, 4 and 8 shards and batch sizes of 1, 2 and 100,
  and require the same accounts and the same counts, also on a multi-threaded
  runtime. Shard and reader tests check that every row reaches the shard that
  owns its client, in file order, and that a full channel loses no rows.
- Integration tests in `tests/cli.rs` run the real binary against the sample
  files in `tests/data/`, each with its expected output where there is one:
  `basic` (the example from the specification), `dispute`, `resolve`,
  `chargeback`, `locked`, `duplicates`, `zero`, `amount_on_dispute`,
  `overflow`, `bad_rows` and `no_header`. They also cover a missing argument,
  an extra argument, an unreadable file, `--help`, and the configuration layers
  (environment, flags and a TOML file).

## Limits

- **Memory.** Streaming keeps the input out of memory. What grows with the input
  is the ID registry and the deposit records, both bounded by
  `max_tracked_transactions` (see [Configuration](#configuration)), at about 40
  bytes per deposit and 7 per withdrawal when the tables are full (computed from
  the table layout and checked on a smaller run). Accounts are at most 65,536,
  about 4 MB. Measured with the reservations off: a million rows hold about 80
  MB, five million rows on one account about 216 MB, and ten million rows about
  430 MB with one shard and 590 MB with four.
- **Speed.** Sharding does not make an in-memory run faster. Parsing dominates,
  at about two million rows a second on the machine used, and handing rows to
  the shards costs more than applying them. The shards pay off only if applying
  a row becomes slow. See [Measured results](#measured-results).
- **Rejected rows are logged one by one.** An input where most rows are rejected
  is slow, and writes a line for each. See the measurement and the remedy under
  [Beyond a toy](#beyond-a-toy-what-real-services-change).
- **One client is one shard.** Its rows are applied one after another, in order.
  Five million rows for a single account ran in the same time with 1 and with 4
  shards, so the idle shards cost nothing, and the reader was the limit.
- **Ordering.** Only within one input. Rows for the same client from different
  inputs have no defined order.
- **Output size.** At most 65,536 rows (about 5 MB in the worst case), written
  once at the end.
- **No persistence.** State lives in memory for the length of one run.

## Measured results

There is no benchmark harness. These are one-off runs of the release build on
one laptop, each run once, on generated files that are not part of the
repository, so read the figures as orders of magnitude, not as precise values.
Every pair of runs below produced byte-identical output.

| Input | Setting | Time | Memory |
|---|---|---|---|
| 1,000,000 rows, 10,000 clients, 60% deposits, 30% withdrawals, 10% dispute-style | 1 shard, default reservations | 0.68 s | 1.19 GB |
| | 4 shards, default reservations | 0.92 s | 1.21 GB |
| | 8 shards, default reservations | 0.87 s | 1.23 GB |
| | 4 shards, reservations off | 0.80 s | 80 MB |
| 5,000,000 rows, all for one client (70% deposits, 30% withdrawals) | 1 shard, reservations off | 2.25 s | 216 MB |
| | 4 shards, reservations off | 2.22 s | 216 MB |
| 10,000,000 rows, 10,000 clients, 97% applied | 1 shard, reservations off | 4.73 s | 429 MB |
| | 4 shards, reservations off | 6.20 s | 593 MB |
| | 4 shards, default reservations | 6.97 s | 1.20 GB |
| 5 rows (the example from the specification) | defaults | 0.02 s | 105 MB |
| 10,000,000 rows, 82% rejected because every account was locked | 1 shard, reservations off | 25 s | |
| | 4 shards, reservations off | 50 s | |

What they show:

- **Sharding does not speed up an in-memory run.** Parsing is the limit, at about
  two million rows a second, and four shards were 15 to 30% slower than one: the
  handoff between the reader and the shards costs more than applying a row. It is
  built for the case where applying a row involves a slow call, which was not
  measured here.
- **One busy client does not stall the pipeline.** With all rows on one account,
  three of the four shards sat idle and the run took the same time as with one
  shard.
- **The default reservations cost resident memory.** Rows land at random places
  in a table, so a run touches nearly every page of what was reserved. They are
  the price of failing at startup instead of mid-run, and they can be turned off.
- **Logging every rejected row is the most expensive thing the program does.**
  The last two rows wrote about 1.3 GB of warnings, and four shards doubled the
  time, because they share the log output. Plain warnings were kept on purpose,
  and rate limiting is listed under
  [Beyond a toy](#beyond-a-toy-what-real-services-change).

A generator for repeatable inputs and a Criterion harness were left out by
choice, and are described there as well.

## Roadmap

Built: the sequential reference loop and the sharded pipeline described under
[Design](#design). Everything below is not built, either by choice or because it
depends on knowing the real services around the engine.

### Left out on purpose

- **A benchmark harness.** A generator of repeatable inputs, uniform and skewed
  so that a few clients are very busy, and a Criterion harness comparing the
  sequential loop with the sharded pipeline for several shard counts, checking
  first that their output is identical. Today there are only the one-off runs
  under [Measured results](#measured-results). A latency benchmark, with remote
  calls in the execution path, only makes sense once we know which services are
  called and where the time goes, so it is not simulated.
- **A tighter shutdown.** The channels close when the reader's senders are
  dropped, which is the right end-of-input signal, but it relies on one
  `drop(senders)` line. Passing the senders to `route` by value would close them
  on every exit path, including an early error. A shard that panics should have
  its message in the error, and the tests should run under a timeout so that a
  hang fails loudly. A server also needs signal handling: stop reading, let the
  shards drain, take a snapshot, and abort whatever is not finished at a
  deadline.
- **Fewer warnings for rejected rows.** Every rejected row is logged. A file
  where most rows are rejected writes a line for each, which was the slowest
  case measured. Logging the first few per reason and counting the rest, with
  the counts as metrics, would keep it fast and still never silent.
- **A faster reader.** Parsing is the limit. The amount is parsed through two
  small allocations per row, which a borrowed parse would avoid, and the ID
  check is a hash insert per row. Parsing on several threads is possible, but it
  must put the rows back in order before the ID check.

### Beyond a toy: what real services change

The sharded pipeline gives the right shape for scaling: state is partitioned by
client, each client has a single writer, queues are bounded and tasks are
cheap. Executing transactions against Redis, SQL or other services changes the
following, in order of importance.

1. **Separate the decision from its effect.** `Engine::process` changes the
   in-memory state immediately. With a remote store, a failed or timed-out call
   would leave memory ahead of the durable record. The usual fix is to make
   `process` return an event, record the event durably, and only then apply it
   to the state.
2. **Head-of-line blocking.** One task per shard serves its clients one row at a
   time, so a slow call for one client delays every client on that shard. More
   shards help. Better is concurrency inside a shard: different clients in
   flight, the same client strictly in order.
3. **Durability and recovery.** State lives in memory today. A real deployment
   rebuilds it by replaying an append-only log (for example one partition per
   shard). Input offsets may only be committed after the rows are durably
   applied, which needs an acknowledgement path from the shards back to the
   reader.
4. **Failures and idempotency.** Timeouts, retries with backoff, poison rows
   and a dead-letter queue. Retries mean the same row can arrive twice, so
   every effect must be idempotent.
5. **Global checks move to the store.** Transaction ID uniqueness (decision D3)
   becomes an atomic insert in the store, such as a unique key in SQL or
   `SET NX` in Redis, with the in-process registry acting as a cache. It also
   works with several readers, which the in-process registry cannot do alone.
6. **Measure with the real services.** A latency benchmark is only meaningful
   once we know which services are called and where the time goes, so it is
   not simulated here. Hot clients cap throughput at 1 / call latency, so the
   benchmark must use skewed traffic.
7. **Observability.** Per-shard queue depth, lag, rejection counts by reason
   (exposed as metrics for alerting), and a correlation ID on every row.

#### Hot clients: what we would see and what to do

Per-client order means one client can only be served one row after another, so
a client that sends most of the traffic limits the whole run. Illustrative
numbers, to be replaced by measurements:

- **What we would see (dashboards).** One shard's queue sits near its capacity
  while the others are almost empty. Time spent by the reader blocked on a full
  channel rises. Total throughput settles at about the hot shard's rate divided
  by its share of the traffic. Rows per shard show the imbalance, and an alert
  on the ratio of the busiest shard to the average catches it early.
- **First question: a hot shard or a hot client?** If many clients collide on
  one shard, a better hash, more shards or moving whole clients to quieter
  shards helps. If one client dominates, no number of shards helps, because
  that client always maps to one shard and its rows must stay in order.
- **Remedies for a dominant client, most effective first.**
  1. *Decide in memory, persist in groups.* The shard keeps the client's state
     in memory, so row k+1 depends on the balance after row k, not on row k
     being stored. Decisions run at memory speed and results are written in
     groups (for example 1,000 rows per call), with the next group being
     decided while the last one is written. With a 5 ms call, per-row
     round trips give about 100 to 200 rows per second for this client, and
     groups of 1,000 rows give orders of magnitude more. This needs the shard to
     be the only writer, and acknowledgements and offsets to be committed only
     after a group is durable.
  2. *Isolate it.* Pin the client to its own shard through a routing table. It
     does not make that client faster, but it stops its full queue from
     blocking the reader and starving the other shards.
  3. *Fewer, larger calls.* Carry several rows per request and cache reads.
  4. *Change the account model.* Split a hot account into sub-balances, with a
     rule for reconciling them. This changes what "available" means, so it is a
     business decision.
  5. *A bigger machine.* Helps the serial CPU step only, never time spent
     waiting for the network.
- **Make rebalancing cheap.** Use a deterministic hash of the client ID, not
  `client % N`, and a fixed number of logical partitions (for example 256)
  mapped onto the shard tasks. Rebalancing then moves whole partitions, and
  going from 4 to 8 tasks does not reshuffle every client.

Other items stay: disputes that arrive before their transaction (a pending
store with a TTL), spilling the deposit map to an external store (a cache in
front of the store, never plain eviction), and transfers between clients that
span two shards.

#### Thousands of concurrent TCP streams

What "thousands of streams" means is open. If each stream is its own job, one
pipeline per connection is overkill. If all streams feed one shared ledger, the
shape of the sharded pipeline carries over: many readers can each hold a clone of
the same senders, a full channel makes a reader wait, and that waiting reaches
the socket through TCP flow control, so a slow shard slows the senders instead of
filling memory.

What would have to change:

- **An async reader.** The reader takes a synchronous `Read`. Sockets need an
  async one, which is where an async CSV reader earns its place, because
  thousands of connections cannot each hold a thread.
- **The ID check.** One reader sees every row in file order. With many streams,
  uniqueness needs a shared structure or the store's unique key, and "first
  appearance consumes the ID" becomes "whoever arrives first", which is not
  reproducible.
- **Shards that outlive a call.** `process_stream` builds its engines and drops
  them when the input ends. A server keeps them running across inputs.
- **What "final state" means.** Streams end at different times, so the output
  becomes a snapshot or a query.
- **Ordering.** Only within one stream. Rows for one client from two streams have
  no defined order.
- **Limits per connection:** a buffer size, timeouts for slow or stalled clients,
  and a cap on connections.
- **The reservations.** The defaults that suit one large run would be far too
  large for many small ones.

#### Running in production: failure and failover

A single pod holding all the state is a single point of failure, and the answer
depends on the input.

**A batch job (a file in, a file out), which is what this is.** A crash loses
nothing: the output is only written at the end, and until then no external effect
has happened. Recovery is to run the whole job again, since the input does not
change, for example as a Kubernetes `Job` with a retry limit. The output should be
written under a temporary name and renamed when complete. For a very long job,
checkpoints (a position in the input and a snapshot of the state) are an
optimisation.

**A long-running service reading a stream, with real side effects:**

| What goes wrong | Consequence | Usual mitigation |
|---|---|---|
| The pod crashes mid-batch | Memory is lost, and we do not know which rows were applied | A durable log as input, for example a topic partitioned by client. Commit the offset only after the rows are durably applied, and resume from it |
| A restart replays rows already applied | Double debits | Every effect idempotent, keyed by the transaction ID. The ID registry is the in-memory form of this |
| Two pods work on the same clients | Split brain: both apply, and the order is lost | One owner per partition, with a fencing token so that a stale pod's writes fail |
| A backup pod sits idle | Wasted, and no help on the same keys | Several pods sharing the partitions. When one dies its partitions move to the others within seconds |
| State must be rebuilt | Slow start | A snapshot plus replay of the log's tail, or state kept in the store |
| A call to a service fails | A stuck transaction | Retries with backoff, then a dead-letter queue. A business rejection, such as insufficient funds, is deterministic and not retried |
| A poison row for one client | That client's later rows are blocked, because their order must hold | Park that client and alert, without blocking the others |

Two points that are easy to get wrong:

- **The mapping survives a restart, the state does not.** `shard_of` is a pure
  function, so after a restart with the same shard count a client lands on the
  same shard. Its balance does not come back by itself. And the mapping holds
  only while the shard count is fixed, which is why a fixed number of logical
  partitions mapped onto the tasks is better than hashing straight to the number
  of tasks.
- **Several pods cannot take batches of one partition at once.** A consumer group
  gives each partition to exactly one consumer. Different clients of one
  partition can be processed concurrently inside that consumer, the same client
  in order, and the offset committed is the highest one below which everything is
  done. Giving clients their own leases and keeping state in a shared store is
  the heaviest option, and only worth it if skew persists.

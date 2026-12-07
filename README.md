# payments-engine

A small payments engine. It reads a stream of transactions from a CSV file
(deposits, withdrawals, disputes, resolves and chargebacks), applies them to
client accounts, and writes the final state of every account as CSV.

It is built around three promises:

- **Money is exact.** Amounts are fixed-point integers with checked arithmetic,
  never floating point.
- **Nothing is skipped silently.** A row that cannot be applied is logged with
  its record number and the reason, counted, and the run goes on. A problem that
  affects the whole run stops it with an error and writes no output.
- **The shape scales.** Clients are partitioned across shards, each shard owns
  its state, and a client's rows are always applied in order, so adding shards
  does not change the answer.

## Usage

```sh
cargo run --release -- transactions.csv > accounts.csv
```

Warnings and the final summary go to **stderr**, so stdout always carries only
the CSV.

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

## Architecture

```
                              transactions.csv
                                     |
                                     v
        +---------------------------------------------------------+
        | THE MAIN THREAD                                         |
        |  (1) reader       input/reader.rs                       |
        |      header check, parse one row at a time              |
        |  (2) ID registry  input/ids.rs                          |--> stderr
        |      repeated IDs, limit, warnings                      |   (warnings,
        |  (3) router       pipeline/route.rs                     |    summary)
        |      shard = hash(client)                               |
        +---------------------------------------------------------+
             |             |             |             |
             | (4) one bounded channel per shard       pipeline/mod.rs
             v             v             v             v
        +---------+   +---------+   +---------+   +---------+
        |channel 0|   |channel 1|   |channel 2|   |channel 3|   a full channel
        |  rows   |   |  rows   |   |  rows   |   |  rows   |   makes the reader
        +----+----+   +----+----+   +----+----+   +----+----+   wait
             |             |             |             |
             | recv_many: up to batch_size waiting rows per wake-up
             v             v             v             v
        +---------+   +---------+   +---------+   +---------+
        | SHARD 0 |   | SHARD 1 |   | SHARD 2 |   | SHARD 3 |   (5) one task
        | Engine  |   | Engine  |   | Engine  |   | Engine  |   each, on the
        | accounts|   | accounts|   | accounts|   | accounts|   worker threads
        | deposits|   | deposits|   | deposits|   | deposits|   pipeline/shard.rs
        +----+----+   +----+----+   +----+----+   +----+----+   engine.rs
             |             |             |             |
             | the channels close when the input ends:
             | each shard returns its Engine and its counts
             v             v             v             v
        +---------------------------------------------------------+
        | (6) MERGE    pipeline/mod.rs  (process_stream)          |
        |     join the tasks, collect every account,              |
        |     add up the counts, sort by client                   |
        +---------------------------------------------------------+
                                     |
                                     v
        +---------------------------------------------------------+
        | (7) WRITER   output.rs                                  |--> stdout
        |     one CSV writer, once, at the end                    |
        +---------------------------------------------------------+
```

| # | Stage | What it does | Code | Settings |
|---|---|---|---|---|
| 1 | Reader | Checks the header, parses one row at a time, so memory does not depend on the input size | `input/reader.rs` | |
| 2 | ID registry | Rejects a repeated transaction ID, in file order, so the check is exact for any shard count. Has a limit, warns as it fills, and stops the run when full | `input/ids.rs` | `max_tracked_transactions`, `capacity_warning_percent`, `preallocate_tracked_transactions` |
| 3 | Router | Picks the shard that owns a row's client with a deterministic hash | `pipeline/route.rs`, `shard_of` in `pipeline/shard.rs` | `shards` |
| 4 | Channels | One bounded queue per shard. A full one makes the reader wait, which is the backpressure | `pipeline/mod.rs` | `channel_capacity`, `batch_size` |
| 5 | Shards | One task and one `Engine` each. Takes up to `batch_size` waiting rows and applies them one by one, counting each and logging a rejected one | `pipeline/shard.rs`, `pipeline/report.rs`, `engine.rs` | `worker_threads`, `preallocate_maps_size`, `preallocate_accounts` |
| 6 | Merge | Joins the shards, collects their accounts, adds up the counts, sorts by client | `pipeline/mod.rs` | |
| 7 | Writer | Writes the accounts as CSV, once | `output.rs` | |

## Behaviour

Where the specification is silent, the rules below are our choices. Those tagged
D1 to D12 are the ones that could change the output; their risks, and who should
confirm them, are in [Open decisions to confirm](#open-decisions-to-confirm).

**Accounts and amounts**
- An account is created by the first successful deposit. A rejected row never
  creates or changes an account.
- A deposit or withdrawal needs an amount above zero, with at most four
  decimals. Zero, negative and over-precise amounts are rejected, never
  rounded (D4, D9).
- The largest amount is about 922,337,203,685,477.5807. A deposit that would
  overflow `available` or `total` is rejected, so every account can always be
  written to the output (D10).
- Type names are lowercase, as in the specification. Rows are assumed to be in
  chronological order.
- A row with more than four fields is read with the extra fields ignored, so a
  decimal comma, as in `1,5`, is read as an extra column and the amount is `1`.
  A row with fewer fields is accepted only where the missing ones are not
  needed: a dispute, resolve or chargeback may omit the amount, a deposit or
  withdrawal may not (D12).
- A row that cannot be parsed is logged with its record number and skipped, and
  the run goes on. The exit code is still 0 (D11).
- Transaction IDs are unique across deposits and withdrawals. A repeated ID is
  rejected, which protects against a partner resending a row. The first
  appearance of an ID consumes it, even if that row is itself rejected, because
  the specification says IDs are globally unique, so any second use is wrong
  (D3).

**Deposit and withdrawal**
- A deposit adds to `available` and `total` and is remembered so it can be
  disputed.
- A withdrawal needs enough `available` funds, otherwise it fails and changes
  nothing. A withdrawal for a client with no account is rejected as "client has
  no account" and creates none, because it usually means the feed is incomplete
  or out of order (D5).

**Dispute, resolve and chargeback**
- They refer to an earlier deposit by ID and carry no amount. If one has an
  amount anyway, it is ignored with a warning and the deposit's own amount is
  used (D8).
- Only deposits can be disputed (D2), and only by the client that owns them. An
  unknown transaction or another client's transaction is rejected, and no
  account is created. With several shards, a dispute that names another
  client's transaction goes to its own client's shard and is reported as an
  unknown transaction, not as belonging to another client. The accounts are the
  same either way, and with one shard the exact message appears.
- A dispute holds the full deposit: `available` falls and `held` rises, and
  `total` is unchanged. If part of the deposit was already withdrawn,
  `available` becomes negative: the client owes the money if the dispute is
  lost (D6).
- A resolve releases the held funds and returns the deposit to its normal state,
  so it can be disputed again (D7). It needs the deposit to be under dispute.
- A chargeback needs the deposit to be under dispute. It removes the held
  funds (`held` and `total` both fall), locks the account and forgets the
  deposit. Otherwise it is rejected and the account is not locked.

**Locked accounts**
- A locked account is frozen: every later row for it, of any type, is rejected
  with a warning and changes nothing. Funds that were under dispute on another
  deposit at the time of the chargeback stay held (D1).

## Open decisions to confirm

The specification leaves these points open, and each could change the output.
Our choice for each is in [Behaviour](#behaviour), tagged with its ID. A decision
stays **open** until the right side confirms it. **Provider** is the partner who
sends us the CSV; **Consumer** is whoever reads our output (accounting, risk, the
next service).

| ID | Situation | Risk if wrong | Ask | Status |
|----|-----------|---------------|-----|--------|
| D1 | A locked account receives more rows | Rows the consumer expects are skipped | Consumer (risk) | open |
| D2 | A dispute names a withdrawal | A disputed withdrawal is ignored | Provider | open |
| D3 | A transaction ID repeats | A valid row that reuses an ID is lost | Provider | open |
| D4 | An amount of zero | A zero row the provider counts is skipped | Provider | open |
| D5 | A withdrawal for a client with no account (the spec says "create a new record") | An empty row is missing from the output | Consumer | open |
| D6 | A dispute after part of the deposit was withdrawn | Balances differ from the consumer's model | Consumer (accounting) | open |
| D7 | A dispute after a resolve | A second dispute is applied where it is not wanted | Provider | open |
| D8 | An amount on a dispute, resolve or chargeback row | The provider meant a partial amount | Provider | open |
| D9 | More than four decimals | A row the provider considers valid is skipped | Provider | open |
| D10 | A balance beyond about 922 trillion | A very large deposit is refused | Consumer | open |
| D11 | A row that cannot be parsed | Operators miss a failing run | Consumer (operations) | open |
| D12 | A row with more than four fields | An amount is read smaller than meant | Provider | open |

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

A complete file with every setting at its default is in
[`payments.example.toml`](payments.example.toml). A test checks that it parses and
matches the defaults, so it cannot drift from the code.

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
the safe forms of eviction are described in
[docs/real-services.md](docs/real-services.md).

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
  and rate limiting is listed in [docs/left-out.md](docs/left-out.md).

A generator for repeatable inputs and a Criterion harness were left out by
choice, and are described there as well.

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
- **Parsing allocates more than it needs to.** Reading a row costs about 7 small
  allocations, most of them from asking the CSV library to trim each field, and
  2 more per amount. Two independent reviews measured it. It was left as it is on
  purpose: the code stays short and readable, which the specification ranks above
  speed. The fix is known and described in [docs/findings.md](docs/findings.md).
- **Rejected rows are logged one by one.** An input where most rows are rejected
  is slow, and writes a line for each. See the measurement above and the remedy
  in [docs/left-out.md](docs/left-out.md).
- **One client is one shard.** Its rows are applied one after another, in order.
  Five million rows for a single account ran in the same time with 1 and with 4
  shards, so the idle shards cost nothing, and the reader was the limit.
- **Ordering.** Only within one input. Rows for the same client from different
  inputs have no defined order.
- **Output size.** At most 65,536 rows (about 5 MB in the worst case), written
  once at the end.
- **No persistence.** State lives in memory for the length of one run.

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

## Other

The AI prompts used to build this are stored in
[docs/payments-engine-prompts.md](docs/payments-engine-prompts.md).

## Roadmap

Built: the sequential reference loop and the sharded pipeline (see
[Architecture](#architecture)). Not built, most important first. The first rows
are about correctness, the rest follow from them. The reasoning for each is in
[docs/](docs/).

| # | Item | Why it matters | First step | Details |
|---|---|---|---|---|
| 1 | Durable state and recovery | State is in memory, so a crash loses it | An append-only log, replayed on restart. Commit input offsets only after rows are durably applied | [real services](docs/real-services.md) |
| 2 | Decision apart from effect, effects idempotent | A failed remote call leaves memory ahead of the store, and a retry must not apply twice | `process` returns an event. A unique key per transaction ID in the store | [real services](docs/real-services.md) |
| 3 | Failover | One pod is a single point of failure | Share partitions across pods, with a fencing token and snapshot plus replay | [failover](docs/failover.md) |
| 4 | Many inputs | One reader and an in-process ID check cannot serve thousands of streams | An async reader, the ID check moved to the store, shards that outlive a call | [TCP streams](docs/tcp-streams.md) |
| 5 | Observability | A flood of rejections is slow, and nothing is measured | Counters per reason, rate-limited warnings, alerts at the 80% and 95% marks | [left out](docs/left-out.md) |
| 6 | Clean shutdown | It relies on one `drop` line and ignores signals | The reader owns the senders, a shard's panic is reported, drain on SIGTERM | [left out](docs/left-out.md) |
| 7 | Hot clients | One client is one shard | Group persistence, isolate its shard, detect it with metrics | [hot clients](docs/hot-clients.md) |
| 8 | Benchmarks | Only one-off runs exist | A generator and Criterion, skewed traffic, a latency test once the services are known | [left out](docs/left-out.md) |
| 9 | A faster reader | Parsing is the limit | A borrowed amount parse, a cheaper ID check | [left out](docs/left-out.md), [finding 1](docs/findings.md) |

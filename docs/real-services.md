# What real services change

What changes when applying a transaction means calling Redis, SQL or other services. Part of the [roadmap](../README.md#roadmap).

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

Other items stay: disputes that arrive before their transaction (a pending
store with a TTL), spilling the deposit map to an external store (a cache in
front of the store, never plain eviction), and transfers between clients that
span two shards.

# Thousands of concurrent TCP streams

What would have to change if the CSVs arrived over many connections at once. Part of the [roadmap](../README.md#roadmap).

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

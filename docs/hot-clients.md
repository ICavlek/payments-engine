# Hot clients

What one very busy client does to the pipeline, and what to do about it. Part of the [roadmap](../README.md#roadmap).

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

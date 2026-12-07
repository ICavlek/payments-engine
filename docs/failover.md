# Running in production: failure and failover

What happens when a pod dies, for a batch job and for a long-running service. Part of the [roadmap](../README.md#roadmap).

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

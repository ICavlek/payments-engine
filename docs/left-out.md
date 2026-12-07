# Left out on purpose

What the engine does not do yet, and why. Part of the [roadmap](../README.md#roadmap).

- **A benchmark harness.** A generator of repeatable inputs, uniform and skewed
  so that a few clients are very busy, and a Criterion harness comparing the
  sequential loop with the sharded pipeline for several shard counts, checking
  first that their output is identical. Today there are only the one-off runs
  under [Measured results](../README.md#measured-results). A latency benchmark, with remote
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

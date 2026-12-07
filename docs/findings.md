# Review findings

Two independent reviews of the finished code, one arguing for it and one against
it, each running the real binary on CSV files it wrote itself. Neither found a
correctness bug or a panic. Output was identical across 1, 4, 8 and 1,024 shards,
across batch sizes from 1 to a million, and across reruns, and failures left no
partial output and no hang. What they did find is listed below. The figures come
from those reviews and were not re-measured by the author. Part of the
[limits](../README.md#limits).

| # | Finding | Evidence | Decision |
|---|---|---|---|
| 1 | The reader allocates about 7 times per row, because the CSV library rebuilds a record to trim it, and 2 more times per amount (a `String`, then a `format!`) | Counting allocator, 1M deposits: 9.0M allocations and 447 MB, against 2.0M and 141 MB without trimming, and 0.39 s down to 0.23 s. A second review: 8.1 allocations and 320 bytes per row, and the read alone 260 ms against 27 ms. Parsing is about 58% of a run | **Accepted: readable code over fast code.** The specification ranks clean code above efficient code. The fix is known: trim each field on borrowed text, reuse one record, and parse the amount from `&str` |
| 2 | Spaces inside quotes (`" 1"`) are rejected | Reproduced | Accepted. Unusual input, and the fix for 1 would remove it |
| 3 | An uppercase header fails the run, and uppercase types are rejected row by row | Reproduced | Accepted. The specification uses lowercase, and the Behaviour section says so |
| 4 | An invalid UTF-8 row is skipped with exit code 0, and record numbers count data rows, not file lines | Reproduced | Accepted |
| 5 | A closed stdout exits 0 silently, and a broken pipe is reported as a "CSV error" | Reproduced | Accepted. Behaviour of Rust's standard library |
| 6 | With a very small limit, both capacity warnings fire together | Reproduced | Cosmetic |
| 7 | The engine's own duplicate check is never reached through the pipeline, and `process_sequential` repeats logic from `route` | Read from the code | Kept: the engine guards its own invariant, and the reference loop is deliberately independent |
| 8 | Sharding is slower than one shard, and a batch size of 1 with a channel of 1 is about eight times slower | Reproduced | Known. See [Measured results](../README.md#measured-results) |

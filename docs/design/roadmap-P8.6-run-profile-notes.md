# P8.6 — A profile of a run's mapping pass: notes

Slice 8.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). **The
instrument landed and the profile has not been taken**: a reading is taken
from the commit carrying its instrument, never from the tree that adds it.
`KD9`'s three cuts are `8.6.1`–`8.6.3`, each its own change for
`--count-pair` to price against its parent
([2026-11-24](../status/history/2026-11-24.md), "P8.6: split, `8.6.1`–`8.6.3`
earned").

**The recipe's call-graph recording is repaired and the profile waits on
that commit.** As first landed, every `perf record --call-graph fp` line it
printed was refused in the image before the workload ran, `perf_event_paranoid
= 2` refusing a call-graph recording that would also take the kernel's chain
(`runs/p8.6-profile-bf19088a.log`); each now records user-space chains alone
(`profile.CALL_GRAPH`, `--user-callchains`, pinned by `test_profile.py`), shown
recording `cycles:Pu` with chains through `pgdt`'s frames over a fixture
(`runs/p8.6-recipe-check/`).

## What the next round takes

- **The profile**: `cd scripts && uv run measure.py --profile-recipe`, steps
  0, 1 and 3 — the tool, the profiling build, and the run block, which
  generates `insert_held` where its stamp is not the harness's, then stages,
  profiles and removes each `INSERT` input in turn. It writes
  `runs/profile-{parse,parse-statistics-data-rss}-{insert_run,insert_held}.{data,txt}`.
  Minutes, so not detached. Both inputs are generated at their stamps, so
  step 3 stages them without regenerating, and step 1 rebuilds only what
  moved since `bf19088a`'s profiling build, which is in its target dir.
- **Read with `perf report -g srcline`**, in the image as the recipe runs it:
  its `perf` is built without `libbfd`, so the printed `.txt` names Rust
  frames by their mangled v0 symbols and expands no inlined frame, and the
  cuts' code is read off the source line each sample's frames resolve to
  through the image's `addr2line`.
- **What it is read for**: over `insert_run`, the share of the three cuts'
  code — `StatementScan::feed_line_boundaries`'s parenthesis count,
  `Run::continues` matching each statement's prefix, and the `Written` row of
  every tuple at the metadata level — against the tuple reader's lexing and
  grammar, and the transcode against the lex (the P8 spec's "How a tuple
  reaches the pipeline" reopens on the second); over `insert_held`, what a
  unit past its chunk costs a line — `ChunkCarry::unit_join`, a `next_chunk`,
  a draw and a bound check each — which D173's "Reopens" waits on.
- **Each cut is priced** by `uv run measure.py --count-pair HEAD` on the tree
  carrying it, detached as the pair has run past ten minutes, its three run
  rows the ones it is read on.

## What the next slices inherit

- **`--count-pair` has three run rows**: `pgdt parse` at the metadata and
  the data level over `insert_run`, and at the metadata level over
  `insert_held` (`count_pair.py`, `COUNT_PAIR_SHAPES`). `--callgrind-recipe`
  places a rise on them as on any row.
- **`inputs.INSERT_RUN_INPUTS` names the two**, read by both instruments.
  `insert_held` is `generate_insert_run_bench.py --held-every 10000
  --held-bytes 4 MiB`: every 10,000th row's `v_long_text` a literal of
  64-byte lines, its unit held past the shipped chunk. No figure reads it:
  `test_register.py`'s `test_every_defined_input_is_consumed` counts an input
  a `--count-pair` row reads as taken, and says why.
- **A recipe generates an input no sweep stages** by
  `profile.generate_line`: the harness's argv and stamp, guarded on the stamp
  as `Stager.ensure_generated` is.

## Negative results

- **The scan-throughput figures are stale by path**, their declared
  generator having moved, though its default output is byte for byte what it
  was (`test_generate_insert_run_bench.py`); `insert_run`'s stamp moves with
  the generator's source, so the next sweep regenerates the same bytes.
- **No query row reads a run**: a query shape names the control's table, and
  a run's replay crosses the scanner the parse rows count. A cut moving the
  replay alone would go uncounted.

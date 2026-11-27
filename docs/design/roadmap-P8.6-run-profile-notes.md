# P8.6 — A profile of a run's mapping pass: notes

Slice 8.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md): the
instrument, and the profile taken from the commit carrying it. `KD9`'s three
cuts are `8.6.1`–`8.6.3`, each its own change for `--count-pair` to price
against its parent ([2026-11-24](../status/history/2026-11-24.md), "P8.6:
split, `8.6.1`–`8.6.3` earned").

## The reading

**Taken at `54f0343b`**: `measure.py --profile-recipe`'s steps 0, 1 and 3,
the profiling build checked to be that tree's by a rebuild compiling nothing
(`runs/p8.6-profiling-build-verify.log`), its four recordings
`runs/profile-{parse,parse-statistics-data-rss}-{insert_run,insert_held}.data`
and their log `runs/p8.6-profile-54f0343b.log`. A profile is read for
proportions, so the shares are in `runs/p8.6-attribution/summary.txt` and
nowhere here.

**Read off every frame's inlined chain, not `perf report`'s symbols.** The
image's `perf` names neither inlined frames nor Rust's demangled names, and
the cuts' code is inlined: the parenthesis count is a callback inside the
lexer. `runs/p8.6-attribution/attrib.py` resolves each sample's frames through
the image's `addr2line -f -C -i` and counts a sample towards every function
in its expanded stack; `summarize.py` beside it prints the terms below, and
`query.py` splits any function by its callees.

Over `insert_run`, at the metadata level, nearly the whole pass is the tuple
reader:

- **`8.6.3`'s row written (`Written`) is about a third of it**, the transcode
  nearly all of that; at the data level, where the row is read, about a sixth.
  The excess sizing beside it (`may_pass_its_bound`, D189) is not spared by
  writing no row: the map records a run's largest row excess at every level
  (D188).
- **`8.6.1`'s parenthesis count is about a twentieth**: the `memchr3` loop in
  `StatementScan::feed_line_boundaries`'s callback, the `begun` test beside it
  negligible, and the rest of the lexer about twice it.
- **`Run::continues`'s prefix match prices at nothing**, too few samples at
  either level. What a restated prefix costs is the reader's crossing of it —
  its head's arms of the grammar and `Read::header`, several hundredths — and
  **the layout `Founding::settle` settles afresh at each statement's first
  tuple** (`RunColumns::layout`, from the header the statement restated), about
  a seventh, which `8.6.2` is re-scoped to
  ([2026-11-26](../status/history/2026-11-26.md), "Decisions reviewed: `8.6.2`
  re-scoped to the layout").
- **The transcode does not dominate the read**: at either level the lexer and
  the grammar together cost about what the transcode does, so the spec's "How a
  tuple reaches the pipeline" does not reopen on this profile. The data level
  adds the row's recording — statistics most of it — at about what the scan
  costs.

Over `insert_held`, half of whose bytes are held units of 64-byte lines:

- **Each held line goes round the chunk loop** — a draw on the ledger
  (`draw_absorbing`, the ledger's own draw the largest part), an absorb with
  its join to the next LF (`unit_join`), a bound check — and that loop is
  close to a third of a metadata-level pass and a fifth of a data-level one,
  where over `insert_run` it does not register. This is the per-line join
  D173 keeps. Its share scales with lines per held byte, so 64-byte lines are
  its worst case among realistic text.

## What the next slices inherit

- **Each cut is priced** by `uv run measure.py --count-pair HEAD` on the tree
  carrying it, detached as the pair has run past ten minutes, its three run
  rows the ones it is read on.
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
- **The recipe records user-space call chains alone** (`profile.CALL_GRAPH`,
  `--user-callchains`, pinned by `test_profile.py`): `perf_event_paranoid = 2`
  refuses a call-graph recording that would also take the kernel's, before the
  workload runs (`runs/p8.6-profile-bf19088a.log`).

## Negative results

- **The scan-throughput figures are stale by path**, their declared
  generator having moved, though its default output is byte for byte what it
  was (`test_generate_insert_run_bench.py`); `insert_run`'s stamp moves with
  the generator's source, so the next sweep regenerates the same bytes.
- **No query row reads a run**: a query shape names the control's table, and
  a run's replay crosses the scanner the parse rows count. A cut moving the
  replay alone would go uncounted, and this profile is of the mapping pass
  only.

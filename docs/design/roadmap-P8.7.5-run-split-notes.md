# P8.7.5 — The parallel mapping pass over a run: notes

Slice 8.7.5 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the pass, a run's pieces read on workers and folded into its block
(D199). Its instrument and readings are `8.7.6`
([2026-11-28](../status/history/2026-11-28.md), "P8.7.5: split, `8.7.6`
earned").

## What `8.7.6` inherits

- **A run is read in pieces only at a stated `--jobs` above one**, and only
  where `interior::arrange` cuts what a `COPY` region's offer would: an
  exact extent, more than one reader the budget affords, and at least one
  of the source's partitions left in the file past the run's start. A plain
  file's unstated `--jobs` is one reader (D2), so a flagless parse reads
  every run serially, as before; `8.15` decides that again.
- **Every figure the slice names is taken at `--jobs 1`.**
  `scan-throughput-warm` and `scan-throughput-nvme` run their `INSERT` row
  at `shapes.SWEEP_JOBS`, 1 (`scripts/measurement/shapes.py`), so a re-take
  reads the serial path this slice leaves unchanged.
  `parallel-scan-throughput`, the figure with a `--jobs` axis and warm and
  cold-NVMe legs, reads one `COPY` plaintext and no `INSERT` input
  (`scripts/measurement/figures/parallel.py`, `PARALLEL_LEGS`), and is the
  one `8.7.6` gives the `INSERT` shape's legs
  ([2026-11-28](../status/history/2026-11-28.md), "Decisions reviewed:
  `8.7.6`'s instrument").
- **The maintainer's quiet-machine confirmation was relayed, not heard**:
  the orchestrating session reported that on 2026-11-27, around 22:00 UTC,
  the maintainer confirmed in that session that the machine was quiet and
  approved the `INSERT` shape's scan-throughput readings, then `8.7.2`'s,
  which `8.7.2`'s split moved to `8.7.5` and this split to `8.7.6`. This
  round took no reading, the readings waiting on `8.7.6`'s instrument and on
  a commit.
- **A guessed piece past the run's end, or entered at a refuted guess, is
  read whole before it is discarded**: a window's pieces are all read before
  any is settled. A guess refuted inside a literal reads on to the first cut
  line past its limit and, where its wrong entry leaves a tuple open there,
  on to that tuple's `)`, up to I71's bound (D195): a cost only a run whose
  literals hold lines mimicking a cut line pays.
- **A `PartitionRead::Whole` source's run pieces read a chunk at a time**,
  `ChunkedRunPiece` taking no first unit read as a `COPY` piece does
  (`scan_partition`): correct, and unpriced on a block-decoding source.

- **`measure.py`'s `INTERIOR` declaration names `interior/run.rs`**
  (`scripts/measurement/figures/declaration.py`), so an edit there stales the
  figures a `COPY` piece's edit does.

## The count pair

`Scanner`'s serial read is untouched in source;
`ChunkedScanner::next_chunk_folding` now reads through `read_drawn` before
`feed`, a split its piece needs to scan on the blocking pool, and
`map_forward`'s `RunStart` arm gained the offer. So the slice is priced by
`--count-pair HEAD` against `3ba3334b` (D108), every row mapping at `--jobs 1`
(`shapes.SWEEP_JOBS`), where the offer declines at once; its table is the tail
of `runs/count-pair-p8.7.5-20261128/log`. All thirteen rows resolve: two
falls, `query --schema-mode strings` and `query --schema-mode typed` over
`arrays`, and eleven rises, each placed by callgrind on the pair's legs, both
reps' placements agreeing: `runs/count-pair-p8.7.5-20261128/callgrind/`,
`<row>-place-{1,2}.txt` the placement, the `PROGRAM TOTALS` lines of each
leg's `.txt` the gate, and `next_event-place.txt`, `map_forward-place.txt` and
`read_drawn-place.txt` the instructions (`instr/` the scripts reading them).
Each rep reproduces its row's change but `query --schema-mode typed`'s two and
`pgdt sql -c`'s second, whose terms outside the allocator are the same in both
reps, mimalloc's moving each total. **All eleven are accepted.**

- **The rise over `insert_held`, 1.070%, is `read_drawn`'s future, one await
  deeper.** `next_chunk_folding` is entered 21,773,229 times on both legs,
  about once a line of a held literal (D173), and costs 66 instructions more
  a call: a second frame and state dispatch around `read_drawn`'s, its
  arguments moved into that state, `read_drawn`'s `Result<Bytes>` moved out
  and its future dropped, `read_drawn`'s body being the parent's
  `next_chunk_folding` less `feed`. `read_drawn`'s poll stays out of line,
  `ChunkedRunPiece::read_chunk` calling it too. Winning it back is an
  `#[inline]` or that call site removed, rework resting on codegen that D108
  refuses, as `M325`'s `ends_run` was; or each caller of
  `next_chunk_folding` — `map_forward`, the backfill's two, `replay`'s,
  `next_chunk` — awaiting `read_drawn` and calling `feed` itself, the order
  `feed`'s `open` check guards spread over every one, not a shape as
  clean. D173 already refuses a cheaper round per line for such a unit.
  Accepted. The layer is about 93 instructions a chunk on every other row.
- **`Scanner::next_event`, unchanged in source, is codegen, not layout**: the
  tree's copy is a different body, 485 instructions shorter and its frame
  smaller, under the release profile's fat LTO and one codegen unit. On a
  `COPY` line its path does the parent's operations with `self` spilled and
  reloaded three times and one more spill and reload, 4 instructions a line
  on every `COPY` row; on a run's, 4 a tuple, the same reshuffle. Accepted,
  as `8.7.1`'s and `8.7.2`'s `next_event` terms were.
- **`map_forward`'s loop pays for the arm's frame**: the `RunStart` arm runs
  once a run, and the loop's per-event blocks are the parent's, reordered,
  with one `lea` of a stack slot rematerialised an event and a loop head's
  `lea` and alignment `nop` a tuple, the frame having grown with the offer.
  Rework resting on codegen; accepted.
- **The rest is layout or once a process**: `memcmp` over the run rows and
  `memrchr` under `query`'s stdout, each called as often on both legs at a
  fraction of an instruction more or less a call; `pgdt::main` moving the
  command's future, larger by the offer's state, about 37,000 instructions
  once.

## Negative results

- **A piece holding its last read while it reads the next deadlocks a
  window wider than its source's buffers**: a `ChunkedScanner` keeps the
  chunk it last fed until the next feed (`KD172`), so eight workers on a
  plain file's four pooled buffers each held one and waited for another,
  `determinism.rs`'s `--jobs 8` legs hanging. `ChunkedRunPiece::read_chunk`
  lets the last chunk go before it reads; the serial read loop, which grants
  no wait, still holds it.
- **A refuted piece is read again after the window drains, not as it
  lands**: one read again while later pieces hold draws they give way to only
  while polled waits on them (D157, D199).
- **A run of no statement is not offered** (`RunEntry::opens_statement`):
  offered, a TimescaleDB fixture's catalog-cache entries with no DDL, which
  the serial pass leaves framing, became blocks of no columns. Only
  `determinism.rs`'s sweep holds such an entry.

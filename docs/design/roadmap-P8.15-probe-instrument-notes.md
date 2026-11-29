# P8.15 — The probe's measurement: notes

Slice 8.15 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
split: this slice is the probe measuring; its readings, its steering and what
a parse says of it are `8.15.1`–`8.15.3`
([2026-11-29](../status/history/2026-11-29.md), "`8.15` split: the probe
measures first").

## What landed

- **`interior/width.rs`'s `Probe`** (`crates/pgdt-mapping/src/interior/width.rs`):
  made at the arrangement's width and handed each window as `Window` — the
  pieces cut, the bytes it carried the block or run forward, how long it took
  and whether it holds the end — answering the next window's width. It holds
  no clock. Made `fixed`, the only way there is, it answers the width it was
  made at whatever it measured.
- **Both dispatches feed it** (`interior.rs`'s `run_region`,
  `interior/run.rs`'s `read_run`): a window is timed from its cut to its last
  piece folded, a refuted piece's second read inside it, and its bytes run
  from its first byte to where the next window begins, or to the block's or
  run's `end_offset` where it holds the end. A `COPY` block's windows
  therefore tile its interior exactly; a run's start where its pieces are
  first dispatched, the head read alone on the leader being no window. Each
  window reads at `probe.width()`, which is the arrangement's count, so no
  cut moved.
- **The event**: `scan window` at `debug` under `pgdt::probe`, with `shape`
  (`rows` or `run`), `width`, `pieces`, `bytes`, `nanos` and `closes`.
- **`PGDT_LOG`** (`crates/pgdt/src/main.rs`, `status_filter`): `Targets`
  directives added to the status output's `INFO`, a stated default level
  replacing it, an unparsable value ignored and said once at `warn` (D200).
  `PGDT_LOG=pgdt::probe=debug` reads the probe and changes no other line.

## What `8.15.1` inherits

- **The instrument is a run's stderr**: every `parallel-scan-throughput`
  `parse` leg already runs at a stated `--jobs` on each device, warm and cold,
  so its reps run under `PGDT_LOG=pgdt::probe=debug` read each window's rate
  at a fixed width without a second sitting. A line reads
  `DEBUG scan window shape="rows" width=2 pieces=2 bytes=147 nanos=321969 closes=true`.
- **A window holding its block's end is not the width's rate alone**: its
  later pieces read past the end and its bytes stop there, so `closes=true`
  windows are read apart, and a block smaller than a window is one.
- **A run's first window is not its first byte**: the run is read alone on
  the leader until a statement keeps its layout (D199), so a run's windows
  sum to less than its bytes.
- **What sets the margin is each fixed width's dispersion between windows**,
  which a step's mean over the probe's window must beat; nothing here reads
  it.

## Negative results

- **No figure is re-taken and no `--count-pair` taken**: the probe adds an
  `Instant` and a disabled `debug` callsite a window, not a row, and changes
  no cut.
- **A compressed source's windows are measured too**: the dispatch is the
  same at any source, though `8.15.2` steers a plain source alone.

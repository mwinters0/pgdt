# P8.15.4 — A plain source recommends a ceiling: notes

Slice 8.15.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
the remainder `8.15.2`'s split left
([`8.15.2`'s notes](roadmap-P8.15.2-climb-notes.md), "What `8.15.4`
inherits"). The decisions are D2, rewritten, and D201.

## What landed

- **`Recommendation`** (`pgdt-io`'s `source.rs`): what
  `ByteRangeSource::default_workers` answers, `Workers(n)` or `Ceiling(n)`,
  one answer a source rather than a second trait method beside the count.
  `LocalFileSource` answers `Ceiling` at `available_parallelism`; the
  compressed sources and a gzip first pass `Workers` as before; the remote
  plain source the default, `Workers(1)`.
- **`ArrangementRequest::of`** asks a ceiling as `Jobs::Ceiling`, and
  **`ArrangementRequest::planned`** — a reader planning its cut before it
  reads — takes it at its floor, `Jobs::Recommended(1)`, the request a plain
  file's replay made before. A stated count is the same to both.
- **`pgdt`'s `Discovered`**: `resolve` (a `parse`) and `resolve_pass` (a cold
  `query`'s mapping pass) ask `of`, so both probe; `resolve_replay` asks
  `planned`. The provider is unchanged: it maps nothing, reading only a
  complete cache, and its replay asks `target_partitions`, never the source
  (`KD112`).
- **The falsified sentences corrected**: `--jobs`' help and the manual's
  account of an unstated `--jobs` over a plain file no longer say it reads
  serially, and `KD9`, `KD112` and `interior.rs`' doc say what a plain
  source now recommends. The status lines are unchanged: a probed `parse`
  prints its ceiling as `jobs=<n> (recommended by the source)`.

## What `8.15.3` and `8.20` inherit

- **Nothing says the count is a ceiling**: `scan started` and `resolved the
  arrangement` print the carved ceiling as any recommended count, and no
  line names the widths the probe kept (`8.15.3`).
- **The readers are carved at the ceiling, not at the width read**: a probed
  pass's budget is the ceiling's chunks, so what a gathering pass's
  statistics may hold is that many chunks short of what one reader left, and
  the width parks the rest with the source alone (D201). Unpriced.
- **A cold `pgdt query`'s mapping pass probes** as a `parse` does; its
  replay reads at one, as before.
- **Every harness shape states `--jobs`** (`shapes._script`), so no figure's
  argv reaches the new default; `8.20`'s row stating none is the first.

## Negative results

- **No figure is re-taken and no `--count-pair` taken**: a stated `--jobs`
  reads as before, and the default it changes is `8.20`'s to read.
- **`determinism.rs`' flagless legs now probe** over the plain fixtures and
  are held to the serial cache unchanged.

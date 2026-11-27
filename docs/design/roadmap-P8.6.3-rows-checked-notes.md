# P8.6.3 — A run whose reader reads no row is checked, not written: notes

Slice 8.6.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), `KD9`'s
third cut, priced in [`roadmap-P8.6-run-profile-notes.md`](roadmap-P8.6-run-profile-notes.md).
No format change; D193 is the decision.

## What the next slices inherit

- **The forward pass says it at the run's first written tuple**, where its
  recorder opens (`OpenRun::tuple` answers whether that recorder folds or
  holds a row), through `ChunkEvents::write_run_rows(false)`; the scanner
  checks each tuple of every line it reads after. The first line's rows are
  written. Every other reader — a back-fill, the eager pass, a replay — says
  nothing and writes every row, as before.
- **Only a metadata-level parse reads no row**: a data-level parse, a strict
  parse at either level, a query's census and a TimescaleDB catalog table's
  recorded rows each read them
  (`a_run_s_recorder_says_as_it_opens_whether_it_reads_the_run_s_rows`).
- **A checked tuple is transcoded into `Checking`**, a sink keeping no row
  (`RowOut::KEEPS`), and the transcoder skips each standard, dollar-quoted and
  bit string for it, none of which refuses a row. An escape string is read
  in full, its value kept from `RowOut::mark` so it is verified as written; a
  `U&''`, an `X''` and a bare number are read as before. The run's findings
  are the written read's.
- **A checked tuple not refused has no row**: `run_row` answers `None` for
  it, a refused one `Some(Err(Unwritten))`, and a `\v` in it is said by its
  statement's end alone. The forward pass, the one reader saying
  no row is read, hands its recorder nothing for it.
- **Its largest row excess is still sized**, for a tuple whose row may pass
  twice it, by the `Sizing` transcode `Closing::sized` runs, since the map
  records it at every level (D188) and a query's carve reads it.
- **Its draws are unchanged** (`KD201`): a held tuple's row, a line's rows
  and a row's excess are drawn for though no row is written.
- **`KD9`'s marker moved to `Run`**, the one reader a mapping pass reads a run
  on, which `8.7.2` makes parallel.

## The price

`uv run measure.py --count-pair HEAD`, the tree carrying the cut against its
parent `0812898c`, every row in the register's container, the tree unedited
from launch to its leg's build; its table is the tail of
`runs/count-pair-8.6.3-20261127/log`.

- **The two metadata-level run rows resolve as falls**: 20.48% over
  `insert_run`, under the third the 8.6 profile gave the row written, the
  check still lexing every value and sizing each excess; 19.44% over
  `insert_held`, whose held-line chunk loop the cut leaves alone.
- **Four rows resolve as rises**, each placed by callgrind on the pair's legs
  (D108), both reps reproducing it: `runs/count-pair-8.6.3-20261127/callgrind/`,
  `finish.out` the gate and `<row>-place-{1,2}.txt` the placement.
- **The data-level run row's 0.065% is the cut's, and accepted.** The checked
  arm of `Closing::tuple` gives `Closing::sized` a second caller, and `sized`,
  inlined into `Read<Closing>::emit` through `stops` on the parent, is called
  out of line on the tree: its self count rises by what `emit`'s falls plus
  about thirty instructions a call, once per tuple its read loop draws for.
  `map_forward`'s closure and `Written::write`, the cut's other changed code
  on the path, fall a little, and the four sum to the rise. Only restoring
  the inline would win it back, a rework resting on codegen that D108 refuses.
- **The three `query` rises are layout** (D108). The one term moving alike in
  both reps is `core::slice::memchr::memrchr`, called as often from
  `StdoutLock::write_all` over the same output on both legs, at a constant
  two and a half instructions more a call; the allocator's and `memset`'s
  terms change sign between reps, and no `pgdt` function moves.
- **Both `COPY` `parse` rows resolve as small falls**, 0.078% at the metadata
  level and 0.002% at the data level, unattributed: D108 places only rises,
  and callgrind on those rows' legs is what would name them.
- `pgdt sql -c` and the four long-line rows are unresolved.

## Negative results

- **No fixture holds a `\v` or a row past twice its tuple**, so the fixture
  differential (`every_fixture_run_is_checked_as_it_is_written`) cannot fail
  on either; the hand-written run in
  `a_run_whose_reader_reads_no_row_is_checked_as_it_would_be_written` holds
  both, and fails with the escape value's mark removed, with an escape string
  skipped, and with the excess left unsized.

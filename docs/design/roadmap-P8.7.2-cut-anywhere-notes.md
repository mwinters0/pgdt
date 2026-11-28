# P8.7.2 — A run's pieces cut anywhere: notes

Slice 8.7.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the cut, the guess and the line numbering a parallel pass needs of a
run's piece, held synchronously over a buffer (D196). A run's recorder across
its pieces is `8.7.3`, a piece read a chunk at a time with its draws `8.7.4`,
the parallel pass and its readings `8.7.5`
([2026-11-27](../status/history/2026-11-27.md), "P8.7.2: split, `8.7.3` to
`8.7.5` earned"). Nothing outside `pgdt-dump`'s tests reads it yet.

## What `8.7.3` to `8.7.5` inherit

- **The API, through `pgdt_dump::internal`**: `RunEntry::at_cut(line)`, the
  guess a cut line names over the run's state as some entry of it stands;
  `RunPiece::cut(entry, at, line, limit)`, a piece stopping only at a cut
  line at or past its limit; `RunExit::at` and `RunExit::line`, where the
  next piece is entered and on what line in the exiting piece's numbering;
  `RunFold::enter(line)`, called before each piece's events are folded with
  the line that piece was handed.
- **A guessed piece is handed `FileLine::FIRST`; a piece read again exactly
  is handed its exit's `line()`**, so it numbers its lines as the piece
  before did and its exact entry's statement line agrees. The run's first
  piece is handed the run's own line, and the fold moves it by none.
- **Pieces past a cut no cut line follows before the next cut are empty**:
  the piece before reads on to the next cut line, wherever it lies.
  `cut_pieces` in `scan/piece/tests.rs` is the leader's loop `8.7.5` writes
  over a source: a window's guesses taken over its first piece's entry, a
  window begun at the first piece whose cut its entry's start passes.
- **A guess needs a kept layout**: `at_cut` answers `None` over a run no
  statement has kept one in, so a window guessed over the run's start reads
  its first piece through the window. `8.7.5` offers a run once a statement
  has kept its layout, or accepts that first window as serial.
- **A cut line between statements can end the run**: a `\t(` line no
  statement takes. The piece reaching it there exits at it; the piece after,
  entered exactly, reads the run's end. No guess is taken at or past the
  run's end in the tests; `8.7.5`'s pieces past it are discarded with the
  piece that read the end.
- **The exit's offset is the next piece's cut line**, asserted at every
  settle: whether a line is a cut line depends on the run's prefix alone,
  its place on the layout kept.

## The count pair

The change reaches `Scanner::next_event` through `piece_line` and
`Run::reach`, each with one caller and so free to inline there, so it is priced by `--count-pair HEAD` against `8a748965`
(D108), the uncommitted tree its leg, every row at the register's 2g. Its
table is the tail of `runs/count-pair-p8.7.2-20261127/log`. The serial read's
source changes only where `Run::continues` calls `restates`, the test it
shares with a cut line, so a rise is codegen there or in `next_event`.

- **The ten rows not reading a run are unresolved.**
- **The three run rows resolve as rises**: 0.006% at the metadata level and
  0.003% at the data level over `insert_run`, 0.020% at the metadata level
  over `insert_held`. Callgrind places them on the pair's legs,
  `runs/count-pair-p8.7.2-20261127/callgrind/`, `<row>-place-{1,2}.txt` the
  placement and the `PROGRAM TOTALS` lines of each leg's `.txt` the gate.
- **All three rows' rise is one instruction a run line in
  `Scanner::next_event`**, the same count in both reps: a register copy,
  `mov %r11,%r14`, at the head of its `InRun` arm, before the `is_piece`
  test, its serial path otherwise the parent's instruction for instruction
  (`next_event-place.txt` beside the placements). `restates` inlines and
  `continues`, `ends_run` and `run_line` are untouched. The arm's piece
  branch, which now hands `piece_line` the line's number and bytes, moved the
  register allocation; only moving a piece's line out of `next_event` would
  win it back, a rework resting on codegen that D108 refuses, as `8.7.1`'s
  `COPY` rows were; accepted.
- **The metadata rows' other terms are the allocator's; the data row's
  are too but for `memcmp`**, which falls in both reps where the pair's
  median, `next_event`'s term to within 263, shows no fall: callgrind's
  run-to-run, a `memcmp` term moving by up to half as much between one
  leg's own reps, unattributed below the function.

## Negative results

- **Every refutation over the fixtures is a `\t(` line holding its
  statement's first tuple** under plain `--rows-per-insert`, where the
  reader knows no arity yet and the statement's header is pending; no
  fixture's cut line lies inside a literal. A worker sees the line before its
  cut line wherever its cut lies before that line's start, and a header
  ending `VALUES` there names a first tuple: a guess `8.7.5`'s readings may
  call for, not taken here.
- **8.7.1's limit stays**: `RunPiece::new` stops at the first line at or
  past its limit, which its tests, cutting at every line, still hold.

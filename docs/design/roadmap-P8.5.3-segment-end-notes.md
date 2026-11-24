# P8.5.3 — A run's segment ends at its first tuple past its limit: notes

Slice 8.5.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records", earned by `KD194`. No format
change; D185 already states the ownership the code now keeps.

## What the next slices inherit

- **Inside a run the scanner's position no longer ends a segment**: the
  post-event check of the position against the limit is skipped while the
  active block is a run (`replay`, `line_past`), so a run's piece ends only
  at its first tuple past its limit (`RunTuple`'s `tuple.offset > seg_limit`),
  a sorted stop, a dynamic filter's skip, or the run's end. A `COPY` block's
  segment still ends at the line crossing its limit.
- **A piece may now read one line past its last owned tuple**: a statement
  header line past the limit is read on to that statement's first tuple,
  which ends the piece with its offset as the token's (`unowned`), where it
  previously ended at the header line's end. Either resumes at the same
  checkpoint.
- **`tests/run_reads.rs`'s
  `a_run_cut_inside_a_line_of_several_tuples_keeps_each`** holds two
  hand-written shapes — statements of one line, and statements whose lines
  hold five tuples — to every row in order at one to seven sub-streams,
  asserting checkpoints land inside lines and the run is cut.

## Negative results

- **A resume token has the same defect, filed as `KD195`, owned by 8.5.4**:
  a batch filled after a tuple with others after it on its line flushes with
  the scanner's position, that line's end, as its token's offset, so a resume
  passes the line's later tuples by as an earlier piece's. Over four one-line
  statements of five tuples, a batch of one resumed after its first row
  answers `[0, 5, 6, …]`; the probe is
  `runs/p8.5.3-token-probe/probe_test.rs`. It is the flush and pause path,
  not the segment end, so not this slice's contract; the next tuple's start
  is not known where the flush is taken.

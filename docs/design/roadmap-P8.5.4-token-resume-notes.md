# P8.5.4 — A run's token resumes at its next tuple: notes

Slice 8.5.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records", earned by `KD195`, struck here. No
format change; D185 already states that a token resumes at the checkpoint
before its offset, and the offset is now the tuple it owns first.

## What the next slices inherit

- **The scanner says where an open run's next tuple starts, where the lines
  it has read show it** (`Scanner::run_next_tuple`, over `Run::next_start`):
  the next tuple a line closed and not yet handed out, else the `(` of the
  tuple the last line ended inside, else `None`, the next starting at or past
  `position`. It is read only between events, when every tuple a line closed
  ahead of the one just handed out is still queued.
- **A run's batch flushed after an event takes that start as its token's
  offset**, the scanner's position where it is `None`; so does a segment's
  last batch where no unowned tuple ended it — a sorted stop's — after the
  unowned tuple's start, which comes first. A `COPY` block's token is
  unchanged.
- **`tests/run_reads.rs`'s
  `a_token_taken_inside_a_line_of_several_tuples_resumes_at_the_next`**
  holds three hand-written shapes — statements of one line, two statements
  sharing a line, and a line ending inside a tuple whose literal holds an
  LF — read in batches of one, stopped after every row and resumed, to every
  row in order, mapped at the spacing and with groups of 64 bytes. Each of
  the two sources of the start is load-bearing: without the fix the first
  shape fails after its first row, and without the open tuple's `(` the
  third fails after its second.

## Negative results

- **The defect reached further than `KD195` named**: a token taken after
  the last tuple a line closed, where that line ends inside the next tuple,
  resumed past the next one's `(` and lost it, with no other tuple after it
  on its line. `pg_dump` writes neither shape, each `--rows-per-insert`
  tuple on a line of its own.

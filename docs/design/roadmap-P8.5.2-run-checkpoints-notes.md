# P8.5.2 — A run entered at a checkpoint: notes

Slice 8.5.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records": every cut lands on a checkpoint.
No format change. The mechanism is D185, rewritten.

## What the next slices inherit

- **A run's segment owns the tuples starting in `(start, limit]`**, or from
  the run's first where `start` is at or before its data (`Segment::owns`),
  and is entered as `SegmentEntry::Header` at its first `INSERT INTO` or
  `SegmentEntry::Checkpoint`, the record's checkpoint at or before the first
  tuple it can own. The replay reads the checkpoint's head from the source
  and resumes the scanner there (`Scanner::resume_in_run`, which now takes a
  `(header, address, syntax)` triple rather than a `Block`), its tuples
  counted from the checkpoint's row; the tuples before `start` are read and
  passed by. Ownership never depends on where a checkpoint is, so a cut not
  on one reads more and stays right.
- **Where each entry comes from**: `cut_blocks` cuts a run's data, or each
  kept run of groups, as a block's and moves each inner bound on to just
  before a checkpoint (`on_checkpoints`); `prune_blocks` prunes a run's groups
  as a block's, a run none of whose groups is kept read not at all
  (`ReplayPlan::segments`, `cut_blocks`); `DynamicBlock` prunes a run, its
  tuple asked of the state as it is read (`at_row` at `RunTuple`), a skip's
  rest entered by `Segment::rest_from` over the record's checkpoints
  (`DynamicRead::checkpoints`); `Segment::resumed_at` takes the block and
  enters a run at the checkpoint before the token's offset. `RunRead::skip`
  is gone; `InCopyResume::in_run` stays, only to keep a `COPY` scanner from
  being prebuilt for a run's pause.
- **A statement holding a refused field is read to its close past any
  limit or dynamic skip** (`draining`), so a piece ending inside it still
  fails the read at its `;` line, as a serial read does.
- **A segment ending before a run tuple it does not own** flushes with that
  tuple's offset as its token's, not the scanner's position past it.

## Negative results

- **A run's header and data offsets are one byte**, so a search start equal
  to the run's data offset cannot say "past the first tuple": a `DEFAULT
  VALUES` run's first tuple starts there. `entered` and `Segment::owns` read
  a start at or before the data as the run's start; no cut, group or token
  yields that offset for any other meaning.
- **A tuple's end is not the next one's start**, as a `COPY` row's LF is, so
  the post-event check of the scanner's position against the limit does not
  end a run's piece; the next tuple's start does, checked as it is handed
  out.

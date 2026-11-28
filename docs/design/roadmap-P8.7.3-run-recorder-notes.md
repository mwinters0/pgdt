# P8.7.3 — A run's recorder across its pieces: notes

Slice 8.7.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md): a piece of an
`INSERT` run recorded as it is read, relative to its entry, and folded into the
run's recorder in file order, held to the run's serial recording (D197).
Synchronous, no I/O; nothing outside `pgdt-mapping`'s tests reads it yet.

## What `8.7.4` and `8.7.5` inherit

- **The API, through `pgdt_mapping::internal`**: `OpenRun::piece(line)`, the
  recorder of a piece entered on `line` as it numbers its lines, an
  `OpenRunPiece` taking `tuple` and `statement_end` as the piece hands them
  out; `OpenRun::absorb(piece, &mut fold)`, called once `fold.enter` has
  been handed the piece's line and before `fold.piece`. Beside them,
  `RunFold::entered` and `RunPiece::{run_columns, write_run_rows}` in
  `pgdt_dump::internal`.
- **`OpenRun::piece` answers `None` until a tuple has opened the run's
  recorder**, and for a run whose rows its pass records (D133). Until then
  the leader reads one piece at a time and records it as the serial read:
  each tuple and statement end folded through `RunFold` first, then handed
  to `OpenRun::tuple` and `OpenRun::statement_end`, a recorder opening at a
  tuple telling that piece's `write_run_rows`, which its exit carries.
  `recorded_in_pieces` in `crates/pgdt-mapping/src/open/tests/pieces.rs` is
  that loop and the windowed one beside it.
- **At the run's end the order is**: the piece absorbed, then its run end's
  `unclosed` folded through `RunFold::statement_end`, then `fold.piece`, then
  `OpenRun::finish` with `fold.end`'s answer — the statement the run's end
  closes being the run's recorder's to end.
- **A refuted piece's `OpenRunPiece` is dropped** with the refusal it held;
  the piece read again takes a fresh one, entered on its exit's `line()`.
- **Each piece holds two piece observers**, the second idle until the
  piece's first statement end; a piece's charge (`8.7.4`) is drawn for both.
- **No count pair**: no function the serial read runs changed.
  `BlockObserver` gained `absorb_run`, and `BlockGatherer::absorb` folds a
  `COPY` piece through `fold_piece`, once a piece.

## Negative results

- **The fixture sweep does not see a piece's places or lines moved wrong**:
  dropping the place shift or the line shift in `Reader::absorb_run` passes
  it, its refusals falling where no cut separates them from their
  statement's start. The hand-written run's test fails on each of six
  mutations — those two, the first statement ended unfolded, a later
  refusal outranking an earlier one in its statement, a held raise dropped,
  and a run's piece observer not reading statements.
- **A run's piece observer is never told `reads_statements`**: its columns,
  copied from the run's, already ignore refusals, so its gatherer would
  answer that it raises nothing. `Reader::piece` copies the run's reader's
  answer instead.

# P8.7.1 — A run's piece read from the entry it is handed: notes

Slice 8.7.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md): a piece of
an `INSERT` run, entered at a line's start inside it and read to a limit,
answering what the run's serial read answers over its bytes relative to its
entry (D194, D195). The serial read loop carries the piece's checks, and its
`--count-pair` prices them ("The count pair").

## What `8.7.2` inherits

- **The API, through `pgdt_dump::internal`**: `Scanner::run_entry`, a run's
  read at the line it stands at — after its `RunStart`, its first line;
  `RunPiece::new(entry, at, line, limit)`, with `base`, `next_event`,
  `run_row` and `end`, which answers a `PieceEnd`; `RunExit::{exact, place,
  settles}`; `RunEntry::{guess, place, held_from}`; `RunFold`; `At`, `Entry`.
- **A piece's events are relative** (D194): each tuple's index and place,
  and the first statement end of a piece entered inside a statement, go
  through `RunFold` before a recorder or a refusal reads them. `Event::RunEnd`
  never leaves a `RunPiece`: the run's end is `PieceEnd::end`, its `unclosed`
  folded through `RunFold::statement_end` before that piece's `piece`, and
  `RunFold::end` makes it the run's. Folding into the block's record and
  recorder is `8.7.2`'s.
- **A piece is handed its line**, and the fold takes every line a piece
  answers as it answers it. So a cut's line must be known before its piece's
  lines are the run's: the LFs before it, which nothing counts yet.
- **A guess settles only where the run's state equals the exit's**,
  `Founding` compared whole but for its count of layouts settled. Under
  `--rows-per-insert` a `\t(` line holding its statement's first tuple stands
  with the statement's header pending and a later one with none, so one line
  shape has two guesses. Two states reading alike can compare unequal — a
  pending header equal to the kept one against `Pending::Restated` — a
  refutation costing a re-read, never a wrong read.
- **An exact entry's buffer begins at its `held_from`**, behind the cut: the
  statement's start where the cut is inside a head over lines, a straddling
  tuple's `(`. A piece owning a straddling tuple reads on past its limit to
  the tuple's `)`, at most I71's bound.
- **No ledger is drawn**: a piece's scanner does not draw (`draws` off), so a
  piece's charge, and KD201's, are `8.7.2`'s. Rows are written or only
  checked as the run's state says (D193).
- **`KD9` is untouched**: nothing reads a run in pieces yet.
- **`scan/run.rs` is past both soft limits**, its function count near the
  hard one (`file_limits.py`): the run's state as a piece's sits there,
  every type of it holding the run's reader or founding, which a child module
  would reach back into (`module_graph.py` counts that a cycle).

## The count pair

`--count-pair HEAD` (D108), the uncommitted tree against its parent
`2409b040`, every row at the register's 2g, the tree unedited from launch to
its leg's build; its table is the tail of
`runs/count-pair-p8.7.1-20261127/log`. Nine rows resolve as rises, each
placed by callgrind on the pair's legs, both reps' placements agreeing:
`runs/count-pair-p8.7.1-20261127/callgrind/`, `<row>-place-{1,2}.txt` the
placement and the `PROGRAM TOTALS` lines of each leg's `.txt` the gate. Each
row's terms outside the allocator are the same in both reps and come within
its terms of the pair's change; a rep's total misses that change only where
the allocator's terms move it, in `query
--schema-mode typed`'s first rep, `pgdt sql -c`'s second and both of `query
--schema-mode typed` over `arrays`. The four long-line rows are unresolved.

- **The three run rows rise 0.691% and 0.282% over `insert_run` and 1.236%
  over `insert_held`, the piece's checks on the serial path, and are
  accepted** ([STATUS](../status/STATUS.md), "Decisions worth another
  look"). Four functions hold
  each rise, at whole instructions a line or a tuple on both inputs:
  `Read<Closing>::code`, 51 a tuple, the `past` test beside `stopped` after
  each punctuation token, 13 a tuple here; `Scanner::next_event`, 48 a line
  over `insert_run` and 50 over `insert_held`, in its per-line path, where
  the run's read is inlined with its piece tests — `Run::reach`,
  `Run::after_line`, `piece_done`, `Run::read`'s `finishing` and `entered`;
  `Read<Closing>::emit`, 5 a tuple, `Tuples::ends`; and
  `InsertReader::line`, 3 a line, `past` cleared and tested. The data-level
  `insert_run` row rises in the same four functions by the same counts.
- **The six other rows rise by ten instructions a `COPY` line in
  `Scanner::next_event`**, 0.772% at the metadata level over `control` and
  0.019% at the data level, the three `query` rows' less five a line fewer
  in `memrchr` on the tree. Its per-line blocks run
  as often on both legs, the same operations with register moves and spills
  added, its frame doubled: the function the run's piece checks grew, its
  `COPY` path unchanged. Only moving the run's line out of it would win it
  back, a rework resting on codegen that D108 refuses; accepted.

## Negative results

- **A reader entered inside a literal opens its literal region**: with none
  open, the rest of the line reads as code, and a `)` inside the value closes
  the tuple the piece stands in.
- **Fixture runs at the default spacing place few checkpoints**, so
  `every_fixture_run_read_in_pieces_reads_as_it_reads_whole` reads them at a
  spacing of 64 bytes too, rows written and only checked: dropping a guessed
  piece's correction of its entered statement's checkpoints fails it and the
  hand-written run's test.

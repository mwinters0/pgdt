# P8.7.4 — A run's piece read a chunk at a time from a source: notes

Slice 8.7.4 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md): a piece of
an `INSERT` run read by the chunked read loop from a source, its cut line found
across reads, drawing on its run's ledger as the run's serial read does (D198),
held to the piece read out of one buffer. Nothing outside `pgdt-dump`'s tests
reads it yet.

## What `8.7.5` inherits

- **The API, through `pgdt_dump::internal`**: `ChunkedRunPiece::cut(entry,
  (at, line), limit, extent, read)`, the piece `RunPiece::cut` reads out of a
  buffer, read from a source; `ChunkedRunPiece::at_cut(base, (from, to),
  limit, (source, extent), read)`, the guessed piece at the first cut line at
  or past `from` before `to`, with its guess, `None` where the piece is empty;
  then `next_chunk(source, drawing)` until `done()`, each chunk's
  `RunPieceEvents` handing out tuples and statement ends with `run_row`,
  `run_columns` and `write_run_rows`, and `end()` the `PieceEnd`. A piece
  swallows its run's `RunEnd`, as `RunPiece` does: it is `PieceEnd::end`.
- **`to` is the caller's bound on where a guess may stand**: the tests pass
  the next cut, or the run's end where they know it, as `cut_pieces` does. A
  worker knowing no run's end passes the next cut; a guess past the run's
  end is `8.7.5`'s to discard with the piece that read the end.
- **A drawing piece is handed a `Drawing` each chunk**, as a serial read loop
  is, its `Holder` one per worker. A held entry's draw is keyed at its
  `held_from`, so the first absorb's draw, at the same key, only grows it.
- **The search draws nothing and parks nowhere**: it holds one read and at
  most `RunEntry::cut_head` bytes of a line. The search's last read is the
  piece's first chunk, unless the cut line's head began in an earlier read.
- **A piece that draws stops at a tuple to draw its excess**, as the serial
  read does, but never at the tuple the piece before owns (`Closing::stops`),
  which that piece draws for; and a tuple it owns past its limit, stopped at
  so, is read again rather than ended (`Run::after_line`).
- **`KD201` holds of a piece as of the serial read**: a piece whose rows are
  only checked still draws for them.
- **What a piece's recorder holds is not drawn here**, its two observers
  (`8.7.3`) among it: the chunked read draws what its carry and its rows
  hold, as the serial read loop does, and nothing else.

## The count pair

The two fixes above change functions the serial read runs: `Closing::stops`,
in a drawing read's per-tuple path, and `Run::after_line`, in the piece path
`Scanner::next_event` inlines. So the slice is priced by `--count-pair HEAD`
against `51fa7c44` (D108), the uncommitted tree its leg, every row at the
register's 2g. Its table is the tail of `runs/count-pair-p8.7.4-20261128/log`.
Nothing else on the serial path moved: `ChunkedScanner`'s constructors,
`next_event` and `end_pass` are untouched, a piece driving `end_pass` from its
own loop.

- **All thirteen rows are unresolved**, the run rows over `insert_run` and
  `insert_held` among them: no median change leaves its legs' spread, so
  neither `next_event`'s piece branch nor `Read<Closing>::code`, where
  `stops` inlines, moved a row as `8.7.2`'s branch moved the run rows. No
  callgrind placement was owed.

`measure.py`'s `INTERIOR` declaration names `scan/chunked/piece.rs` beside
`scan/piece.rs` (`scripts/measurement/figures/declaration.py`).

## Negative results

- **A `ChunkedScanner` started at an exact entry's `held_from` with an empty
  carry never ends**: its scanner stands past the buffer's start by the held
  bytes, so the carry pass scans nothing and keeps the whole read as the next
  chunk, again and again. The held bytes must be the carry's unit before the
  first absorb, as a given-up unit is before it is restored.
- **A drawing piece's exact exit carries a reader whose literal boundaries
  differ** from a buffer read's, the stop at a tuple and its re-read leaving
  other scratch; everything else it answers, its exit's offset, line, place
  and held bytes included, is the buffer read's. The fixture sweep reads
  without drawing and compares a piece's answers whole.
- **The fixture sweep reaches neither fix**: it reads without drawing, and
  no fixture's tuple passes twice it. Each is pinned by the hand-written run of
  `a_run_s_pieces_drawing_on_a_ledger_read_as_ones_drawing_none`, a cut line
  inside a literal of a tuple holding an `X''` string; dropping either fails
  it.

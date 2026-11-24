# P8.3.10 — The scanner reads a run: notes

Slice 8.3.10 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). A cache-format
bump (`CACHE_FORMAT_VERSION` 91): a run's `row_count` is its tuples, not its
statements, so a `--rows-per-insert` run's count moves.

## What the next slices inherit

- **A run is three events**: `Event::RunStart` (its table and its first
  line's offset), `Event::RunTuple` per tuple (its `(` to just past its `)`,
  and its index in the run) and `Event::RunEnd` (its tuples, and just past
  the last line it read). The map takes the start and end as it takes a
  block's (`Builder::on_run_start`, `on_run_end`); nothing reads a tuple yet.
  `8.3.7` gives the run its block from these, `8.3.8` hands each tuple on as
  its row where `RunTuple` is handed out now.
- **Where a run starts is `StatementScan::in_flight`**: a token fed since the
  last `;` or abandon, as psql's buffer begins at its first token (I96).
  Whitespace, a `--` comment, a block comment and a meta-command begin none.
  A line opening `INSERT INTO` inside another statement — a multi-action
  rule's — is that statement's `Line`.
- **The scanner's own lexer is not fed a run's lines**: the reader's
  `StatementScan` is the run's lexer, and the scanner's is abandoned where the
  run ends. So `Line::ends_statement` and `DollarQuoteEnd` are never raised
  inside a run, a `$$` value included.
- **A run ends without consuming the line that ends it**: the scanner hands
  out `RunEnd` and reads that line again outside, so it may open the next run,
  a block or a large-object region. Between statements a blank line is
  absorbed; a `--` line, a `COPY` header or `BEGIN;` beginning between tokens
  mid-statement ends the run too (D172's fallbacks).
- **What the scanner holds is the reader's `held_from`**, while a statement is
  in flight, released between statements; a unit past the bound is refused
  naming the run (`LineOf::Insert`), by `hold` and by the read loop's
  `hold_to_bound` alike. `Error::LineTooLong`'s `table` is now a `LineOf`.
- **A statement after a `;` on the same line is read from there**
  (`Run::read`), its tuples the run's. A statement naming another table there
  is read as the run's: only a line's first statement is held to the run's
  table.
- **`ChunkedScanner::next_chunk_of`** (tests only) drives a read loop over a
  file in memory as `next_chunk` does, the kept rest included; `scan/tests.rs`'s
  `each_event` reads through it.

## Negative results

- **`KD9`'s third cut is gone with `Mode::InsertRun`**: no line of a run is
  lexed twice, the scanner's lexer never seeing it. Two cuts remain, `8.6.1`'s
  parenthesis count and `8.6.2`'s prefix matched before the reader lexes it.
  But a run's line now costs the reader's tokenizing and grammar besides its
  lexing, which the map's run never paid; `8.6`'s profile prices it.
- **`KD106` keeps only its comment-block part**: a run a `COPY` header,
  `BEGIN;` or a dollar quote interrupts is ended by the scanner, never dropped.
- **No figure is re-taken**: the `INSERT` shape's scan figures are stale by
  path already; a `COPY` row's path is unchanged, and a line outside a block
  is checked for a run's start and, in a run, its pending tuples.

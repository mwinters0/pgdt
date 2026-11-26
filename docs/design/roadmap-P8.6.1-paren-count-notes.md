# P8.6.1 — A run's statement scan leaves the parenthesis count to its reader: notes

Slice 8.6.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), `KD9`'s
first cut, priced in [`roadmap-P8.6-run-profile-notes.md`](roadmap-P8.6-run-profile-notes.md).
No format change; D172 now says who counts a run's parentheses.

## What the next slices inherit

- **The tuple reader counts a statement's parentheses itself**, in
  `Read::code`'s punctuation arm, over the `(`, `)` and `;` it cuts as tokens
  anyway, `Parse::depth` reset with its statement and at a tuple it stops at.
  Its `StatementScan` lexes alone (`feed_line_uncounted`), keeping only
  whether a statement is in flight, which the reader clears at the `;` it
  finds (`StatementScan::ended`). The scanner's own `StatementScan`, every
  statement's outside a run, counts as before.
- **The reader steps over psql's `\;` and `\:` and counts on**, where it read
  the rest of the line as done and took the scan's `;`; a meta-command still
  ends the line's reading, with no `;` on it, as the lexer reads it.
- **`the_reader_ends_a_statement_where_the_scanner_does`** holds the two
  rules equal over the shapes where they could part: a `;` inside an open
  parenthesis of a refused tuple, a column list or a conflict target, a `)`
  with none open, `\;`, `\:`, a meta-command, a `--` comment, regions and
  multi-line statements. Each of the depth test and the `\;` step fails it
  when removed.
- **`KD9`'s marker moved to `scan/run.rs`** (`Founding::settle`), where both
  remaining cuts lie.

## The price

`uv run measure.py --count-pair b2f3772f..33a48032`, the cut's commit against
its parent, every row in the register's container; its table is the tail of
`runs/count-pair-8.6.1-20261126-2252/log`.

- **The three run rows resolve as falls**: 4.06% at the metadata level over
  `insert_run`, of the order the 8.6 profile gave the count; 2.33% at the data
  level over it, the same absolute count, the statement scan being alike at
  both levels; 2.05% at the metadata level over `insert_held`.
- **Every `COPY` row is unresolved**, each median within a millionth of its
  parent's, as a cut touching no line outside a run should leave it.
- **No rise to place** (D108), so nothing was read with `--callgrind-recipe`.

## Negative results

- **The grammar's state cannot stand in for the count**: it knows the depth
  only while it accepts tokens, and a refused statement still ends at psql's
  `;`, so the reader keeps a counter rather than reading depth off `State`.

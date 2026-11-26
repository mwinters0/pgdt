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

`uv run measure.py --count-pair HEAD` on the tree carrying the cut, launched
detached: `runs/count-pair-8.6.1-20261126/log`, its handoff `HANDOFF.md`
beside it. **Not yet read**; the box waits on it. The rows it is read on are
the three run rows (`count_pair.py`, `COUNT_PAIR_SHAPES`); every `COPY` row
should come back unresolved, the cut touching no line outside a run.

## Negative results

- **The grammar's state cannot stand in for the count**: it knows the depth
  only while it accepts tokens, and a refused statement still ends at psql's
  `;`, so the reader keeps a counter rather than reading depth off `State`.

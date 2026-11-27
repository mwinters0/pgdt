# P8.7 — A run's line starts, lexed from each state they can be in: notes

Slice 8.7 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the entry-state speculation of "A run is held to the device-bound
target", the lexer's half. A run's piece read from its settled entry is
`8.7.1`, the parallel pass and its readings `8.7.2`
([2026-11-27](../status/history/2026-11-27.md), "P8.7: split, `8.7.1` and
`8.7.2` earned"). No crate code reads it yet, and nothing moved in the cache.

## What the next slices inherit

- **`lex::speculate`, unreachable but by its tests** (`lex.rs` expects its dead
  code outside a test build). `Speculation::lex(piece, standard_strings)`
  lexes a piece of whole lines from each `Entry` — `Code`, `Plain`, `Escape` —
  and `settle(from, piece)` takes the exit of the entry `from` stands in, or
  lexes the piece again from `from` where `Entry::of` finds it outside the
  set. `Lexer::lines` is the lexing a line at a time it runs, each line's LF
  stripped, the last unended where the file ends it.
- **A piece is cut at a line's start**, as a `COPY` piece resyncs to one, and
  its speculation covers its bytes to the start of the next piece's.
- **The lexer's state is all it speculates.** A piece entered between tokens
  does not know from it whether it stands between statements or between a
  statement's tuples, and one entered inside a literal starts mid-tuple, the
  tuple the piece's before it. Under `pg_dump`'s output a line between tokens
  is an `INSERT INTO` or, under `--rows-per-insert`, a `\t(` tuple of a
  statement whose header is a line above; reading that place is `8.7.1`'s.
- **Every fixture run's every line starts inside the set**, the hand-written
  ones included, a few dozen inside a plain literal and one inside an escape
  literal (`every_fixture_run_settles_where_the_serial_lexer_does`). A piece
  entered outside it is held by the hand-written run in
  `lex/speculate/tests.rs` alone: a literal a quote after the newline
  continues, a `/* */` comment, a quoted identifier, a bit string and a
  dollar-quoted body, each over a line.
- **A quoted name holding an LF leaves the set**: `pg_dump` quotes a table's
  or a column's name with no escape for an LF (`fmtId`), so a run naming one —
  any run of such a table, a `--column-inserts` run of such a column — starts
  a line inside a quoted identifier, its piece lexed serially. No fixture
  names one, and a line after it starts between tokens in no place the bullet
  above lists.
- **A speculation lexes its piece three times**, and the three do not
  converge under `pg_dump`'s output: entered at the wrong one of `Code` and
  `Plain`, a line's literals are read as code and its code as literals, each
  `'` toggling the two. So a run's piece is read from a guessed entry instead,
  and `8.7.1` strikes `Speculation`, keeping `Entry`
  ([2026-11-27](../status/history/2026-11-27.md), "Decisions reviewed: a run's
  piece read from a guessed entry").

## Negative results

- **A line's start needs no backslash state.** The spec's "`E'…'` adding a
  backslash state" holds of a cut at any byte; a backslash ending a line
  inside an escape literal escapes its LF, and the lexer ends the line there,
  so the next line starts inside the literal, which `Escape` is.

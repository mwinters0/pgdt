# P8.3.6 — The scanner owns the statement end: notes

Slice 8.3.6 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), as the
2026-11-23 split rewrote it. No format change; the run is still the map's
`Mode::InsertRun`, which `8.3.10` replaces.

## What the next slices inherit

- **One statement-end rule, psql's `;`**, in `insert/statement.rs`
  (`StatementScan`, moved there from `map/`): the first `;` outside every
  region at no parenthesis's depth, a `)` with none open closing nothing
  (D172). `feed_line` returns it as an offset into the line (`Fed::semicolon`);
  what follows it on the line is the next statement's, its parentheses
  counted from zero. The trailing-`;` test and `statement_complete` are gone.
- **The scanner lexes through it**: `CopyScanner` holds a `StatementScan`
  where it held a `Lexer`, and each `Line` carries `between_tokens` and
  `ends_statement`. It abandons a statement — parentheses forgotten, region
  kept — wherever the map closes one with no `;`: a dollar-quoted body's
  close, a `--` line between tokens, a `COPY` header, `BEGIN;`.
- **`Builder::feed_line` takes the `Line`**, and `Mode::Statement` closes on
  `ends_statement` and on a `--` line where `between_tokens`; nothing in the
  map lexes a statement but the run. `map/tests.rs` drives the builder
  through a scanner (`feed`), so a test's lines carry the scanner's answers.
- **Three scans still lex an `INSERT` run's line**: the scanner's, the
  map's run's own (`insert_run_line`), and, once `8.3.10` feeds it, the
  reader's, which ends a statement at its scan's `;` rather than counting
  parentheses itself. Handing the reader the scanner's `Fed` and boundaries,
  and dropping the run's scan with `Mode::InsertRun`, is `KD9`'s third cut;
  until then the scanner's parenthesis count is new work on every run line.
- **A line holding two statements answers with its first `;`**: a scanner
  reading a run begins the next statement past it, as
  `InsertReader::statement` does.

## Evidence

Every fixture's map — the generated sets, `edge_cases.sql`, and the five
hand-written `INSERT` dumps with their references — at `40471665` against
this tree differs in one span: `ceiling.sql`'s `commented` run counts two
statements where its `INSERT …; -- a comment after the statement` was joined
to the next (`runs/p8.3.6-statement-end/`, its `README.txt` the command).

## Negative results

- **psql's `BEGIN ATOMIC` tracking is not modelled** (`KD187`): neither rule
  before this slice nor this one holds a SQL-standard body's `;` to end
  nothing, so a v14-or-later function's definition splits into spans.
- **The scanner is not psql alone**: an unterminated statement's open
  parentheses would hold every later `;`, so it ends a statement where the
  map's fallbacks do (D172).
- **No figure is re-taken**: those declaring the scanner or the map are stale
  by path, and an `INSERT` shape's scan now counts parentheses twice.

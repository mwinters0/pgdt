# P8.8.1 — The restoring-major floor: notes

Slice 8.8.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which
statements are read", the floor half of 8.8's split. The mechanism is D186;
the literal rule's amendment is [`roadmap.md`](roadmap.md), "A literal is
guaranteed in `*_out`'s form and never read past `*_in`'s".

## What the next slice inherits

- **`MajorFloor` is `pgdt-query`'s** (`options.rs`), beside `Inheritance`,
  and every front end reads it by its number: `--restoring-major-floor`,
  `PgDumpOptions::restoring_major_floor`, `pgdump.restoring_major_floor`,
  `:restoring-major-floor=`. Its bounds are the fixtures' majors, held to
  `pgdt_fixtures::VERSIONS` by
  `a_floor_spans_the_majors_the_fixtures_are_generated_at`, so a new major
  moves them or that test fails.
- **`MajorFloor::reading` is the one place a construct's floor is stated**:
  the table's refusal, the replay, `pgdt info`'s line and its JSON `floor` all
  ask it. P46 aligning another instance adds its arm there, and the scanner
  must already write that construct's row as the floor reads it, as it writes
  a `\v` tuple's as v17 reads it.
- **A table's refusals are settled per floor at read** (`Refusals::of`): each
  run's first unread and first `\v` statement, in file order, ahead of the
  other refusals, so a read under 17 refuses at a later unread statement by
  its own line and a read under none at the `\v` one.
- **`Error::InsertStatementUnread::floor`** is the floor reading the statement,
  `Some(17)` for a `\v` one; each front end spells its own flag from it.

## Negative results

- **Testing a floor-17 read under several sub-streams found `KD194`**: a
  run's segment stops at the scanner's position past its limit, so a line of
  several tuples cut at a checkpoint inside it loses those after its first.
  The probe is `runs/p8.8.1-run-cut-probe/probe_test.rs`. Not this slice's
  contract, and a rework of 8.5.2's tested cut, so `8.5.3` takes it; this
  slice's test writes `pg_dump`'s shape, one tuple a line, which is not
  affected.
- **The floor is not in the resume fingerprint**: a token taken under one
  floor and resumed under another either reads the same rows or is refused
  at the plan.
- **The manual states `\v` beside "Where PostgreSQL majors differ"'s table,
  not as a row of it**: every row there is a type input the comparison oracle
  asks (`scripts/oracle_differences.py`, `MANUAL_ROWS`), and an escape
  string's `\v` is the lexer's, which no oracle literal reaches.

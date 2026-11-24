# P8.11 — An unread and a `\v` statement's line in the map: notes

Slice 8.11 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "The row
unit, and the positions the map records". A cache-format bump
(`CACHE_FORMAT_VERSION` 107): a run's `unread_statement` and
`vertical_tab_statement` each persist the line beside the offset (D177, D180).
The fixtures' persisted indexes did not move: no fixture holds either.

## What the next slices inherit

- **`pgdt_model::StatementLine { offset, lines }`** is
  `UnreadStatement::line` and `vertical_tab_statement`'s type: the line's
  start and the LFs to it from the block's data, as `RunCheckpoint` counts
  them. `address.line.after(lines)` is the line psql numbers. A read
  refusing at either names its line from there, reading nothing back, which
  is what `8.5`'s refusal and `info --detail`'s line for it read.
- **The scanner's `StatementStart { offset, line }`** is what `RunEnd::unread`
  and `vertical_tab` carry, absolute, and `in_block(data, line)` makes the
  record's. The map and the back-fill's `reads_as_recorded` both go through
  it.
- **A run resumed at a checkpoint names its first statement by that
  checkpoint**: the tuple's offset and line. The line that statement begins
  on is behind the resume, and the checkpoint keeps no count to it. Before,
  the offset was the statement's start. Nothing reads a resumed run's
  findings yet. `8.5`'s replay refuses from the record before it reads, and
  must not compare a resumed run's findings to the record's.
- **`pgdt_dump::internal::line_at` has no production caller**: every line a
  run's record names is counted by its pass. `tests/lines.rs` holds each
  record's statement lines to it.

## Negative results

- **No fixture holds an unread or `\v` statement past its run's first
  line**: every run of the `refused` fixture is refused at its first, and
  none holds a `\v`. So `every_fixture_s_blocks_stand_on_the_line_psql_numbers`
  checks only zero LFs. `a_run_s_unread_and_vertical_tab_statements_stand_on_their_lines`
  covers the rest: a literal spanning lines before either statement, a
  statement beginning after another's `;` on the same line, and reads of 5,
  64 and 1 MiB.

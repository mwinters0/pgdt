# P51.5 — The fold answers as the serial scan does at a block's end and a piece's first error: notes

The rule is "D52" ([`decisions.md`](../design/decisions.md)), what a restore reads "I91"
([`postgres-invariants.md`](../design/postgres-invariants.md)). A piece tells the leader the line the file's end closes
(`PieceScan::unended`) and hands over the scans it made before it failed; `BlockEndings::hold` judges both, in file
order, and raises what the serial scanner would. No byte is read for it. The serial scanner and the leader ask one
function whether a `\.` with no LF is refused (`unended_refused`).

## What changed for a reader of a dump

- **A block closed by `\.` CR at the file's end is now closed by the split too**, in a block of bare-CR rows or of none. Its
  `\.` line has no LF, so the region states its lines beside its end (`RegionScan::Closed`): counting one for every
  `\.` line, as the leader did, would put the scanner a line on.
- **An archive's block, or any other no scanner entered at its header, is held to its first row's ending by one reader
  too** (`Scanner::holding_endings`). A split held it already, so the same archive was refused at four readers and mapped
  at one. An archive holding such a row, which no `pg_dump` writes, no longer maps at one reader.
- **A directory's file cut between its `\.` and the LF after it condemns its own table alone, at any count of readers**
  ("D312"). One reader failed the run on it. The call is under STATUS's "Decisions worth another look".
- **A back-fill of a block that has lost that LF says the block changed**, as for one that lost its `\.` whole.

## Evidence

`runs/51.5-serial-answers/mutations.py` takes each part out in turn, and each then fails a test; what it printed is
`mutations.log`. The tests are in `interior/tests.rs`, `tests/scan.rs`, `tests/stated_end.rs` and
`tests/directory_rows.rs`. Nothing was timed: the added work is a comparison a piece and one more a read at the file's end.

## What the next slices inherit

- **51.6 owns `KD265`**, the same fault in an `INSERT` run's split: a piece that fails drops its recorder, and with it the
  refusal an earlier statement of the piece raised. Seen at two and three readers, under strict values, a refused value
  followed by a line past the bound; the serial read names the value
  (`runs/51.5-serial-answers/kd265-probe-run_split.rs`, `probe_kd265`, a copy of `tests/run_split.rs` to put back in its
  place). The fix is this slice's: the piece answers what it recorded beside its failure.
- **51.8**: `scan_read` is told whether its chunk ends the file, and tells the unended line only then. A stream still
  being indexed learns its end from a read, so a piece cut before that end was known must still pass it.
- **`fixtures::build_index` is the serial oracle at any parallelism it is given.** A test that a split maps alike goes
  through `map_file`.

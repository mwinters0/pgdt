# P41.2 — The position type: notes

What the next slices inherit. The type is `pgdt_core::Position`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D298".

## What holds one

- Every `Error` field that is an offset in the dump. `ScanCancelled` and
  `MapIncomplete` keep a `u64`: each is how much of the file a map covers, not an
  address in it.
- The ledger: a draw's key, where a reader stands, what `Ledger::waiting` answers
  and an instrumented build's `LineEvent`.
- `BlockId`, so neither it nor what is keyed by it is `Copy`.
- `ResumeToken::offset`, and where a batch begins, the key sub-streams are merged
  on: `TableStream::batch_position`.

## What still counts in the file alone

- **A reader's arithmetic is `u64`, and `Position::in_file` marks where it meets a
  position.** Outside tests, `rg 'Position::in_file' crates` is the list: the
  scanner's refusals and draws, the mapping pass's and its recorder's, the replay's
  draws, tokens and batch starts, and the filter's field errors. The batch builder's
  errors are derived already, from the block's position it is made with. Over an
  entry's own source (41.3) each is an offset in that entry, so the entry has to reach
  each of them with the source; a block's own position is `BlockAddress::header`, from
  which `at` and `past` derive the rest.
- **`BlockAddress::header` answers in the file**, the persisted address holding
  offsets alone. Giving it the entry is the cache's change, 41.7's; what reads
  `header` or `id` then follows with no edit.
- **The map's findings name offsets as `u64`** (`DiagnosticKind`'s
  `header_offsets`), and so do `pgdt info`'s listings.

## What it costs a plain dump

The pair is `runs/count-pair-41.2-rework-20261212/log`, against the slice's parent:
two rows resolved a rise, one was unresolved and the rest fell.

- **Both rises are `RowBatcher::push`, and are accepted**: `pgdt sql -c` and the typed
  `query` over `arrays`. Callgrind (`runs/callgrind-41.2-20261212/`, `r04` and `r05`
  against the parent's legs in `b04` and `b05`) counts its hottest loop run as often as
  the parent's and one instruction longer, which is more than either row's whole rise.
  The loop's source is the parent's; what the slice changed in `push` is on refusals,
  which those runs never reach. Rework resting on codegen is D108's refusal. Handing the
  builder its block's position at construction did not move it, and stays for what it is:
  a refused row's position derived from its block's.
- **The ledger asks which readers to park only where something passes the room**
  (`State::rebalance`, `Readers::latest`), and a draw looks its line up once. Asked on
  every stand and draw, as the parent does, the comparison of positions is a rise at the
  metadata level over `insert_held` (`runs/count-pair-41.2-20261212.log`).

## What the next slices should know

- **`EntryName::place` is the entry's place in the table of contents, not its dump
  ID**, which that order does not follow (`fixtures/16/edge_cases/custom.list` lists
  3449, 3451, 3448). A position made with the dump ID there orders lines wrongly and
  fails nothing.
- **A position clones a shared name in an archive**, an atomic count each, so one is
  made a chunk, a block or an error at a time, never a row.
- **`Error` stays within 120 bytes**, a test holding it: `FieldRefused` and
  `InsertFieldRefused` box their declared type for the word a position added.

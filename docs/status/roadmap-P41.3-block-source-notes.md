# P41.3 — A block's own source: notes

What the next slices inherit. What a block is read through is
`pgdt_dump::internal::block_source`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D299".

## What gives an archive's block its source

- **`block_source` answers the file's source for a block of the file and refuses one in
  an archive's entry**, the one arm to change as an entry is read. The back-fill, a
  query's census and the replay follow with no edit, and a test hands a plan sources that
  are not the file's (`a_replay_reads_each_block_through_its_own_source`).
- **`BlockAddress::header` brings the entry**: every offset a block's reader raises,
  draws or publishes is made from it, the filter's errors included.
- **One source a block, held for the plan's life** (`BlockSources`): two lookups of one
  block are the same `Arc`, which is what keeps a decoder and its index. `block_source`
  itself is asked again by each back-fill of a block, so one building a source an ask
  would lose what the last built.

## What still reads or asks the file

- **The forward pass and the eager test reader**, which read the file from its start, and
  an archive's table of contents, which lies in it.
  Outside tests `rg 'Position::in_file' crates` is those three, `BlockAddress::header`, the
  scanner's own default start, `RunPiece` (the piece out of one buffer, tests alone), a
  fresh resume token and batch position, the arrangement's refusal of a file's decoder,
  and `RunFloor`'s below.
- **`RunFloor::wider_decode_refusal`** names an offset in the file, the source raising
  it knowing no entry. A zstd entry whose window passes the floor would be refused at an
  offset with no entry named: 41.10's.
- **The watch is asked of the file alone**: what a query checks as it ends
  (`TablePartitions`) and what completes a first pass's reads. An entry's own first pass
  has nobody completing it: 41.10's.
- **The plan's notes on compression and a source's recommended worker memory** are the
  file's, an archive's entries each having a decoder of their own the arrangement does
  not carve for: 41.10's too.

## What it costs a plain dump

The pair is `runs/count-pair-41.3-rework-20261213/log`, against the slice's parent,
`bc733417`: two rows resolved a rise, four were unresolved and the rest fell. Both rises
are accepted. Callgrind's legs are `runs/callgrind-41.3-20261213/`: `rework` is the build
the pair counted, and `tree` the one before its draw was reworked
(`runs/count-pair-41.3-20261212/log`).

- **The metadata level over `insert_held` is the draw** (`place-rework.sh held 1`, the
  whole of the pair's rise). A unit held past its chunk is joined a line at a time and
  drawn for at each (D157), so there a position is made a line, not a chunk. `draw_here`
  and `draw_absorbed` take what their reader is in and an offset, making a position only
  where the ledger keeps one, and `Holder::begin` moves the one it is handed into its
  wait's key. What remains is a draw testing for an entry the parent's build knew was
  absent, and the call of `begin`, which the compiler inlined there and does not here:
  the first is the position's own price, and an `#[inline]` for the second is D108's
  refusal.
- **The back-fill at `--jobs 1` over `insert_run` is codegen** (`place.sh backfill`): the
  re-read loop and `Scanner::next_event` each call what the parent's do, as often, the
  loop a few instructions a row longer and `next_event` fewer. The slice changed nothing
  either runs a row. Callgrind ran `tree` there, whose two functions are `rework`'s
  instruction for instruction (`same-code.txt`).

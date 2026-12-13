# P41.10 — Compressed entries read: notes

What the next slices inherit. An entry's decode is `pgdt-io`'s `source/entry/decode.rs`, over
each codec's forward pass, its reasons [`../design/decisions.md`](../design/decisions.md),
"D306". Every archive fixture is read as `pg_dump` wrote it and written again uncompressed,
under lz4 and under zstd, each held to its plain twin (`tests/archive.rs` of `pgdt-mapping`,
`pgdt-query` and `pgdt`).

## Where the places are missing or the data is cut (41.11)

- **`EntryUnplaced` is the one refusal of an entry's rows left**, under any method. An entry
  walked to is opened by `EntrySource::new` at its start, the codec the archive's.
- **The hint is taken from the first placed entry as the archive is opened**
  (`announce_entry_decode`). With no place stated, a zstd archive's decode is charged the
  least window, so its entries are refused under a floor too small for the difference and
  otherwise read past their charge: a place found by walking has to reach that hint before
  a run is carved.
- **A cut archive ends as either of two refusals**: `EntryDamaged` where the file ends inside
  a chunk, at the file's byte, and `EntryUndecodable` where the chunks end inside the
  stream, at the entry's compressed byte. The plaintext before the cut has been answered.

## What the koji check and the user's record owe (41.12)

- **A parse of a compressed archive recommends one reader**, its `--jobs` refused nothing and
  bought nothing: each worker stated is charged a decode though an entry is read by one.
- **A query that stops inside an entry compares no check of it**, so a damaged trailer is
  refused by a read of the whole table and not by a `LIMIT`.

## What it holds

- **A reader holds two chunks and its decode**, lz4's charged at its legacy maximum
  ([`../design/decisions.md`](../design/decisions.md), "D285"). The charge is arithmetic, held
  to no reading: an archive's peak and speed are unmeasured, as the spec has it.
- **An entry's source gives back its decode and its chunks as a replay leaves it**, a plan
  holding one source an entry for its life, an uncompressed entry's chunks among them.

## What moved for a plain dump

- **No count pair was taken.** What changed runs a block, a segment or a plan: the row loop,
  the scanner and the file's reads are as they were.

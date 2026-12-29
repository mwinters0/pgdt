# P51.4.6 — A framed entry's piece holds the parcel it is in between its chunks: notes

The rule is "D343" ([`decisions.md`](../design/decisions.md)): over a file compressed whole an uncompressed custom
entry's advice is `PartitionRead::Holding`, and a `COPY` piece reads it by a `ReaderThread` whose read keeps the parcel it
is in in a `ParcelHold` (`crates/pgdt-io/src/source/hold.rs`). The hold keeps a parcel without knowing its type,
which only the compressed layer names, `BlockingRead` lying above it.

**Who holds: that piece alone.** `scan_partition` is the one caller of `ReaderThread::holding`. An `INSERT` run's piece, a
query's scan, a pulled stream and a serial loop read as before the slice, so none was read again. The parcel is let go
with the chunk, by one call (`ReaderThread::let_go`), so no loop drops the one and keeps the other; and by a read the
budget no longer affords a parcel.

## What was read

By hand and in no figure, `runs/51.4.6-held-parcel/`: `README.txt` holds each prediction, the command and what became of
it. Medians of 8, back-filled, by the shipped builds, a peak beside each where it was held to one:

| Input | Jobs | This tree | 51.4.5's | 51.4.1's |
|---|---|---|---|---|
| `framed_w23.dump.zst`, four parcels a pallet | 4 | 3.94 s, 362 MiB | 5.29 s, 381 MiB | 4.70 s, 395 MiB |
| the same | 8 | 2.56 s, 640 MiB | 3.83 s, 698 MiB | 3.23 s, 702 MiB |
| `framed.dump.zst`, one parcel a pallet | 8 | 2.00 s | 2.04 s | |
| `control_w23.zst`, a plain dump, no piece holding (`second/`) | 4, 8 | 3.40 s, 2.03 s | 3.42 s, 2.04 s, level | |

- **Decodes of the 129 parcels of `framed_w23.dump.zst`: 135 or 136 at four jobs, 130 to 132 at eight**, by a build that
  prints them (`count.patch`), in 16 runs.
- **That count and `control_w23.zst`'s row are of the tree before `ParcelHold` moved out of the compressed layer**
  (`second/`), what is held and when unchanged by it. The walls above were read again after, the file read the same 1.16 to
  1.29 and 1.12 to 1.19 times over.
- **Each half is held by a test failing without it** (`mutations.log`): the piece holding, a wait letting go, the read
  keeping the parcel, the last let go before the next is claimed, no parcel kept where the budget affords none, a holding
  read asking for no more than it needs, and the advice.
- **A holding read asks for no framed byte past its chunk's.** Every other asks 4 KiB at the least (`FRAMED_READ_LEAST`),
  so that a plain file is not read a few bytes at a time; where a chunk ends within that of a parcel's end the read then
  runs into the next, and the read after begins in the parcel let go. By the test, over parcels of 128 KiB and from four
  readers up, chunks of 1 KiB made 340 to 524 decodes of 192 and those of 16 KiB 237 to 265, against 192 to 195 without
  the overrun (`overread.log`). At the default chunk, a mebibyte, it is rare.

## What is decoded again still, and is accepted

One to seven decodes past the 129. The review's trial of a hold traced what it left to a pallet's first, dropped with
nothing kept beside it but firsts nearer the fold, more being wanted than is kept, and accepted it
([2026-12-28](history/2026-12-28.md), "A framed entry loses the parcel it is reading"). These were counted and not traced,
so that they are the same is unchecked.

## What the next slices inherit

- **51.6**: an `INSERT` run's piece reads by chunks viewing nothing between two, as a framed entry's did. Over a whole-file
  codec the hold is there to take: `ReaderThread::holding` in place of `new`, the run's draws letting go already, all
  going by `draw_absorbed`. Its advice is `Whole` over a bare file, so what a run's piece asks is its own to say.
- **51.8.1**: a stream still being indexed gives a holding read nothing to hold (`PassRead`), its reads being the pass's.
  Where its fold comes to cut pieces, that is the arm to answer.
- **A framed piece waiting for a chunk's slot holds its parcel** (`DecodeBudget::policy`). It cannot wait on a sibling's
  parcel, the parcel pool allocating past its count rather than waiting ("D5").
- **Unread still, of a framed entry**: a budget tight enough to park a reader, which a test alone holds, and any archive
  but one generated input.

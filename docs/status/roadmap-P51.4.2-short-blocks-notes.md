# P51.4.2 — A compressed dump of blocks a few pallets long, at four readers no slower than at one: notes

The rule is "D342" ([`decisions.md`](../design/decisions.md)): a block's fold tells its source how far it has come
(`ByteRangeSource::hint_folded`), and the parcel cache drops last what the fold is still to read
(`crates/pgdt-io/src/source/compressed/parcels.rs`, `Retention::first_dropped`). It closes the part of `KD258` this
slice was given; what a query decodes again, and the little a block dear to gather does, is left there, unowned. **It
opens another there**: over pallets of several parcels a back-fill is slower than before this slice, 51.4.3's to close.

## What was read

By hand and in no figure, `runs/51.4.2-short-blocks/`: `README.txt` holds each prediction and what became of it, and
`after.sh` and `count.sh` take the readings again. The file is `mid.sql.xz`, 20 blocks of five and a half pallets.

- **The count came first and names the cause**: at four jobs the tree this slice found decoded 201 parcels of the file's
  111, at one job 112 and at 24 jobs 112. The built tree decodes 134 to 138 at four and 112 at one and 24.
- **Four jobs take 9.3 s**, 15.8 before and one job 13.6. Three take 9.0 s against 10.6; one and 24 are level.
- **Nothing else read moved the wrong way, and every file read has one parcel a pallet**: back-filled at four the file
  takes 6.7 s against 7.1, one large `.xz` table is level at 4 and 24 jobs, and a large `.lz4` table back-filled, the
  block dear to gather, takes 1.88 s against 1.97 at four and 1.03 s against 1.16 at eight. Over pallets of several
  parcels it did (`runs/51.4.2-review/`): 51.4.3.
- **That `.lz4` back-fill reads 1.03 to 1.05 times its file at four**, 1.10 to 1.21 before, and 1.01 to 1.03 at eight,
  1.32 to 1.40 before: little of a parse's part of `KD258` is left, and what is stays there.
- **The rule needs the fold's place.** Read off the parcel being decoded alone, inside the cache, the order takes 12.0 s
  at four jobs where the place takes 9.0 (`trial-first.log`), and it would change what every query keeps. The place
  changes what a query keeps only where one reads beside a fold, its parcels then dropped first, which nothing here does.

- **Dropping the furthest ahead alone broke the bill `M462` holds a split to**: that parcel is often one a reader is on,
  so nothing was freed, and the piece before it decoded a second copy for its last line. A dropped parcel still viewed
  is found by a claim instead (`Retention::viewed`), in a query's reads as in a fold's. With 24 copies of the test at
  once, 2 runs of 4,000 pass the bill, and 23 of 4,000 on the tree this slice found (`alive-built.log`): that test can
  fail on a loaded machine, less often than it could. What is left is taken for `KD263`, 51.10's, and was not traced.

## What no test holds

- `tests/parcels_alive.rs` fails with the drain put back to use alone, at 411 decodes and more against a bound of 353.
  Taking out the place told at a block's end, ahead of the wait for the pieces past it, fails nothing: over `.xz` that
  place is in the parcel the last piece folded began in, and only a pallet of several parcels tells them apart.
- That a compressed entry, a directory's file, a fetched source and a pass that has handed over each pass the hint on is
  held by no test of its own, only that an entry's sources answer every method of the trait. The framed entry's and the
  tar member's arithmetic is tested.

## What the next slices inherit

- **A decode a block is still made twice, and one more waited for.** The last piece out reads its last line into the
  parcel past its own, decoded alone while the block's end waits, about 0.13 s a block here. Stopping the pieces past
  the end is refused ("D341").
- **51.4.3**: the parcel furthest ahead of a fold is often one its piece is in the middle of, viewed by none between two of
  its chunks. No test tells a pallet of several parcels from one of one.
- **51.6**: an `INSERT` run tells no place, so its parcels are dropped by use alone. The fold it joins tells it, and a
  run's piece reads by chunks from its start, so it needs what 51.4.3 gives a block's.
- **51.7 and 51.8**: a pass passes the hint on only once it has handed over, no fold cutting its file before. When it
  files its parcels in the cache ahead of its readers, it has to answer the hint itself, by its own index, or the
  parcels it runs ahead by are dropped by use alone. **51.7's test holds it**, the pass's passing-on being held by none
  today, before its hand-over and after.

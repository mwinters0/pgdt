# P51.4.4 — A parcel still wanted is kept past one nobody wants: notes

The rule is "D342" ([`decisions.md`](../design/decisions.md)), in P51's spec's order: `Retention::first_dropped`
(`crates/pgdt-io/src/source/compressed/parcels.rs`), and `Held::taken` beside each parcel, set as a claim is answered. It
closes a fold's part of `KD258`, which a query and a parse dear to gather keep.

**Not finished**: P51's spec now drops a pallet's first both its readers have taken and nobody views with those gone by,
and this tree keeps it until the fold is past it. What that saves and what it owes is
[2026-12-28](history/2026-12-28.md), "51.4.4 reviewed: a first nobody wants goes with those gone by"; the readings below
are the tree's without it, and are taken again with it.

## What was read

By hand and in no figure, `runs/51.4.4-drop-order/`: `README.txt` holds each prediction and what became of it,
`readings.sh` takes them again. Medians, each pair in one sitting; the tree before is the phase's for the first row and
51.4.3's for the rest:

| Back-fill | Before | This tree | Decodes, before | This tree |
|---|---|---|---|---|
| `control_zst_long.zst`, 4 jobs, against the tree before the phase | 13.95 s | 13.26 s | | |
| the same against 51.4.3's | 15.75 s | 13.20 s | 400 or 401 of 395 | 395 |
| `control_zst_long.zst`, 8 jobs | 13.57 s | 13.41 s | | |
| `control_w23.zst`, 4 jobs | 4.07 s | 3.46 s | 153 to 157 of 129 | 129 |
| `control_w23.zst`, 8 jobs | 2.62 s | 2.05 s | 154 to 156 of 129 | 129 or 130 |
| `control_gz.gz` in a 0.05% checkpoint budget, 4 jobs | 2.44 s | 2.10 s | 157 or 158 of 128 | 128 |
| the same at 8 jobs | 1.46 s | 1.37 s | 155 to 157 of 128 | 132 |
| 6 blocks of 5.5 pallets of four parcels, 4 jobs | 5.42 s | 4.67 s | 154 to 158 of 129 | 129 or 130 |
| the same at 8 jobs | 3.46 s | 3.01 s | 150 to 153 of 129 | 131 |
| `mid.sql.xz`, 4 jobs | 6.69 s | 6.62 s | | |

- **No run of the long file was slow**, 13.45 s at most in 12, and `mid.sql.xz` at the metadata level is level, 8.64 s
  against 8.76.
- **It holds less**: the long file peaks at 1.44 GiB against 1.90 at four jobs and 1.73 against 2.14 at eight, no decoder
  being begun beside those kept; `control_w23.zst` at 355 MiB against 403 and 631 against 698. The readers' bills are
  2.18 and 2.73 GiB, 308 and 639 MiB. So `control_w23.zst` at four jobs is 47 MiB over its bill, as 51.4.3's binary is
  by 95, where the prediction was no higher: some 15 MiB is its statistics and the rest is unattributed.
- **A gzip dump gains as a zstd one does.** lz4 with such pallets is unread.

## A test mended beside it

`streamed_line.rs`'s gathering test failed once in this slice's check, 4 KiB past its 4 MiB limit, and passed in the
check before it on the same code. Some 3 MB of what its first pass read was the test binary's own pages, on the tree
this slice found as on this one (`line.log`); the failure itself did not recur in 1,800 runs of that pass. It now reads each
type once unjudged, and a judged pass reads 0.7 MB at most (`warm.log`), a held line 16.

## What the order leaves

- **The parcel a block ends in is decoded twice** where the last piece is through it before the fold is near: no order
  knows a block's end sooner. This was not foreseen, two readers making 197 decodes of 196 in the test and not 196.
- **From four readers up, a pallet's first now and then**: with a piece past the width one more is wanted than is kept,
  until that piece's line is read and its fold told. Traced over the test, in 49 of 66 such drops a first both its
  readers had taken was kept over the one dropped, which the condition still to land mends; the gzip file at eight jobs
  is the one read here that gains by it.
- So the test's limit is 5 past the file's parcels, one for the block's end and four firsts. It was four before the
  first run, the end's term added on the trace. 1,000 runs, 24 at once, make 201 of 196 at most. The tree this slice
  found makes 203 and more at each count on an idle machine, and on a loaded one now and then 201 or fewer at two or at
  four readers, never at six (`test-found.log`), so the test fails on it by one count or another.
- **The parcels alive keep their one past the bill from four readers up**, `KD263`'s: 1 run in 8 at four on a loaded
  machine, where such a first is decoded again. Two readers are held to the bill.

## What the next slices inherit

- **51.6**: an `INSERT` run's piece reads by chunks, so each parcel it is in is one gone by between two reads, and goes
  first, at once. Its own reads must end as a block's do before its fold tells its place
  ([51.4.3](roadmap-P51.4.3-held-parcel-notes.md)).
- **51.7 and 51.8**: the order keeps a pallet's first, read off the index. A pass's pieces begin in parcels that are no
  pallet's first, and its parcels filed and not yet taken look like ones gone by; `Held::taken` is unset on them.
- **51.8 is the first to fold blocks of unstated end over pallets of several parcels.** No command does today: a zstd,
  gzip or lz4 dump's first parse is one reader's, and a back-fill's blocks state their ends. There the pieces past a
  block's end decode what the next block reads again: in a test over a held index, not kept (`short.log`), 8 blocks of
  five and a half pallets of 16 parcels make 840 to 872 decodes of 705 at two readers and 1,101 to 1,156 at four,
  51.4.3's order 900 to 974 and 1,195 to 1,215. The order costs none there, and most of that waste is not its to spare.
- **A last line longer than a read takes a parcel twice**, so the one the fold comes to can be dropped before its piece
  has it, a decode more; no test reads it.

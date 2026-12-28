# P51.4.4 — A parcel still wanted is kept past one nobody wants: notes

The rule is "D342" ([`decisions.md`](../design/decisions.md)), in P51's spec's order: `Retention::first_dropped`
(`crates/pgdt-io/src/source/compressed/parcels.rs`), and `Held::taken` beside each parcel, set as a claim is answered. It
closes a fold's part of `KD258`, which a query and a parse dear to gather keep.

## What was read

By hand and in no figure, `runs/51.4.4-first-gone-by/`: `README.txt` holds each prediction and what became of it,
`readings.sh` takes them again. Medians, each pair in one sitting; the tree before is the phase's for the first row and
51.4.3's for the rest, whose decodes are `runs/51.4.4-drop-order/`'s:

| Back-fill | Before | This tree | Decodes, before | This tree |
|---|---|---|---|---|
| `control_zst_long.zst`, 4 jobs, against the tree before the phase | 13.91 s | 13.14 s | | |
| the same against 51.4.3's | 13.86 s | 13.17 s | 400 or 401 of 395 | 395 |
| `control_zst_long.zst`, 8 jobs | 13.52 s | 13.20 s | | |
| `control_w23.zst`, 4 jobs | 4.03 s | 3.43 s | 153 to 157 of 129 | 129 |
| `control_w23.zst`, 8 jobs | 2.50 s | 2.04 s | 154 to 156 of 129 | 129 |
| `control_gz.gz` in a 0.05% checkpoint budget, 4 jobs | 2.42 s | 2.09 s | 157 or 158 of 128 | 128 |
| the same at 8 jobs | 1.44 s | 1.31 s | 155 to 157 of 128 | 128 |
| 6 blocks of 5.5 pallets of four parcels, 4 jobs | 5.30 s | 4.60 s | 154 to 158 of 129 | 129 |
| the same at 8 jobs | 3.42 s | 2.96 s | 150 to 153 of 129 | 130 or 131 |
| `mid.sql.xz`, 4 jobs | 6.69 s | 6.59 s | | |

- **No run of the long file was slow**, 13.54 s at most in 16 at four jobs.
- **It holds less** over zstd: the long file peaks at 1.43 GiB against 1.85 at four jobs and 1.67 against 1.99 at eight,
  no decoder being begun beside those kept; `control_w23.zst` at 364 MiB against 390 and 644 against 693. The readers'
  bills are 2.18 and 2.73 GiB, 308 and 639 MiB, so `control_w23.zst` at four jobs is 56 MiB over its bill, inside the
  256 MiB allowed beside it (`MEMORY_UNPOOLED_BOUND`): some 15 MiB is its statistics and the rest is unattributed.
- **A gzip dump gains as a zstd one does.** lz4 with such pallets is unread.

## What a first both have taken costs where a pallet is one parcel

**A first parse of `mid.sql.xz`, blocks of five and a half such pallets, is about 4% slower for it**: at four jobs and the
metadata level 9.21 s against 8.85 by one binary with the condition and without, slower in each of 6 pairs, and 9.08
against 8.84 by the two builds, in 11 of 12. It decodes as many parcels either way, 133 to 138 of 111; which one it
decodes again is what costs. There every parcel is a pallet's first, so those past a block's end that its pieces have read
go nearest first. Traced (`runs/51.4.4-one-parcel-review/`), the next block finds the parcel it begins in and the one
after, and waits for its third while it is still narrow; without the condition it loses its fourth and fifth instead.
Against 51.4.3's binary, 8.70 s, it is level only in that the middle halves overlap. The condition is held to
pallets of several parcels since ([51.4.5](roadmap-P51.4.5-several-parcels-notes.md)).

**An uncompressed custom archive inside a zstd file is slower than before the phase at eight jobs**, over such pallets, which
this slice did not read: [2026-12-28](history/2026-12-28.md), "A framed entry loses the parcel it is reading". 51.4.6
mends it.

## A test mended beside it

`streamed_line.rs`'s gathering test failed once in this slice's check, 4 KiB past its 4 MiB limit, and passed in the
check before it on the same code. Some 3 MB of what its first pass read was the test binary's own pages, on the tree
this slice found as on this one (`line.log`, `runs/51.4.4-drop-order/`); the failure itself did not recur in 1,800 runs of
that pass. It now reads each type once unjudged, and a judged pass reads 0.7 MB at most (`warm.log`), a held line 16.

## What the order leaves

- **The parcel a block ends in is decoded twice** where the last piece is through it before the fold is near: no order
  knows a block's end sooner. Two readers make 197 decodes of 196 in the test in 4 runs of 10.
- **From four readers up, a pallet's first now and then**: with a piece past the width one more is wanted than is kept,
  until that piece's line is read and its fold told.
- So the test's limit is 5 past the file's parcels, one for the block's end and four firsts. 1,000 runs, 24 at once, make
  200 of 196 at most (`counts.log`). The tree this slice found makes 203 and more at each count on an idle machine, and on
  a loaded one now and then 201 or fewer at two or at four readers, never at six (`runs/51.4.4-drop-order/test-found.log`),
  so the test fails on it by one count or another.
- **The parcels alive keep their one past the bill from four readers up**, `KD263`'s: 13 runs in 1,000 at four on a loaded
  machine, where such a first is decoded again. Two readers are held to the bill.
- **A last line longer than a read takes its neighbour's first twice**, which is all a claim tells, so that first can go
  before its own piece has it, a decode more; a unit test holds what happens then. What a dump of such lines pays over
  pallets of several parcels is unread.

## What the next slices inherit

- **51.6**: an `INSERT` run's piece reads by chunks, so each parcel it is in is one gone by between two reads, and goes
  first, at once. Its own reads must end as a block's do before its fold tells its place
  ([51.4.3](roadmap-P51.4.3-held-parcel-notes.md)).
- **51.7 and 51.8**: the order keeps a pallet's first, read off the index. A pass's pieces begin in parcels that are no
  pallet's first, and its parcels filed and not yet taken look like ones gone by; `Held::taken` is unset on them.
- **51.8 is the first to fold blocks of unstated end over pallets of several parcels.** No command does today: a zstd,
  gzip or lz4 dump's first parse is one reader's, and a back-fill's blocks state their ends. There the pieces past a
  block's end decode what the next block reads again: in a test over a held index, not kept
  (`runs/51.4.4-drop-order/short.log`), 8 blocks of five and a half pallets of 16 parcels make 840 to 872 decodes of 705 at
  two readers and 1,101 to 1,156 at four, 51.4.3's order 900 to 974 and 1,195 to 1,215. That was read before a first both
  have taken went sooner, and most of that waste is not the order's to spare.

# P51.4.3 — A piece holds the parcel it is in, over pallets of several: notes

The rule is "D325" ([`decisions.md`](../design/decisions.md)): each read of a `COPY` piece's own rows ends where the
parcel it begins in does (`PartitionRead::next_len`, `crates/pgdt-io/src/partition.rs`), so the piece views that parcel
until it is through it, and what the fold's place drops first ("D342") is no parcel decoded again. The cache is told
nothing new, and the reader is billed the parcel already. It closes the part of `KD258` this slice was given.

## What was read

By hand and in no figure, `runs/51.4.3-held-parcel/`: `README.txt` holds each prediction and what became of it,
`walls.sh` takes the readings again and `trial.py` puts the drop orders' switch in the tree and takes it out. Medians,
against 51.4.1's binary, the tree before the fold's place was told, in the same sitting:

| Back-fill | 51.4.1 | This tree | Reps |
|---|---|---|---|
| `control_zst_long.zst`, 4 jobs | 17.6 s, slow in 17 | 17.7 s, slow in 15 | 20 |
| `control_zst_long.zst`, 8 jobs | 13.5 s | 13.4 s | 8 |
| `control_w23.zst`, 4 jobs | 4.27 s | 4.10 s | 10 |
| `control_w23.zst`, 8 jobs | 2.72 s | 2.45 s | 10 |

- **The fold's place costs no decode.** Over the long file at four jobs it decodes 400 or 401 of 395 parcels a run, and
  dropping by use alone the same. It is slow in 4 runs of 6 by either. At its least the file is read
  1.18 times by the place, in the 20 reps, and 1.17 by use alone: the review's open question is answered.
- **`mid.sql.xz` at the metadata level takes 8.9 s at four jobs and 13.6 at one.**

## The slow run's cause

The traces (`trace.*`) bear out what the review read off the code. The parcel decoded again is each pallet's first, by
the piece before it, for its last line. That decode takes a decoder's place, a standing one is dropped as surplus
(`Decoders::surplus`), and the reader it stood for begins its pallet again, up to 63 parcels back. A slow run has
several of those restarts far into a pallet, a fast one at most one. It is there by use alone as by the place, so it is
not this slice's: readers begin a pallet again since 51.3's fold, and it costs the wall since 51.3.1's piece out past the
width (`runs/51.4.3-order-review/before.log`).

**An order that keeps each pallet's first parcel was slow in none of 6 runs**, the parcels a piece has gone by being
dropped before it (`firsts` in `trial.py`): 13.0 to 13.4 s, 396 decodes. It is a trial and not built; 51.4.4 builds it.

## What the next slices inherit

- **51.6**: an `INSERT` run's piece still reads by chunks from its start and views no parcel between two of them. Before
  its fold tells its place, its own reads must end as a block's do; `Reads::end` in `crates/pgdt-mapping/src/interior.rs`
  is the shape.
- **51.7 and 51.8**: a pass that files its parcels in the cache states where they start on its advice, or its pieces read
  by chunks and the place drops the parcel each is in.
- **51.10.1**: a neighbour's first parcel dropped before the last line ending in it is read is one of `KD263`'s two causes,
  and over pallets of several parcels it happens at nearly every pallet. `firsts` would leave the other alone.

## Tests

`tests/parcels_alive.rs` has a block over pallets of 16 parcels, held to one decode a parcel and one more a pallet. It
fails in 40 runs of 40 with a piece's reads put back to chunks, and passes in 60 of 60 as built (`test-chunked.log`,
`test-built.log`). Its limit on parcels alive is one past the readers' bill, that decode being `KD263`'s; the tests
over one parcel a pallet keep the bill itself.

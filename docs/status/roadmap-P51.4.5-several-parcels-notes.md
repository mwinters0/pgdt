# P51.4.5 — A pallet's only parcel is kept though both its reads have come for it: notes

The rule is "D342" ([`decisions.md`](../design/decisions.md)): a first both its reads have taken goes with the parcels gone
by where its pallet holds several, and there alone (`Retention::first_dropped`,
`crates/pgdt-io/src/source/compressed/parcels.rs`). It is asked of each parcel's own pallet, not of the file, so the
last pallet of a file of several, where it holds one parcel, is kept as the wanted firsts are.

## What was read

By hand and in no figure, `runs/51.4.5-several-parcels/`: `README.txt` holds each prediction and what became of it,
`readings.sh` takes them again. Medians, by the shipped builds in one sitting:

| File | 51.4.3 | 51.4.4 | This tree | Reps |
|---|---|---|---|---|
| `mid.sql.xz`, first parse, metadata, 4 jobs | 8.92 s | 9.32 s | 8.73 s | 12 |
| the same back-filled | | 6.62 s | 6.59 s | 6 |
| `control_zst_long.zst` back-filled, 4 and 8 jobs | | 13.20, 13.10 s | 13.16, 13.11 s | 8 |
| `control_w23.zst` back-filled, 4 and 8 jobs | | 3.42, 2.04 s | 3.41, 2.07 s | 8 |

- **The first parse is faster than 51.4.4's in 12 pairs of 12**, the middle halves apart, and no slower than 51.4.3's.
- **`control_xz.xz` and `control_lz4.lz4` at 4 and 8 jobs decode as many parcels as by 51.4.4's build**, the bytes read being
  equal in every cell, and no cell is slower.
- **The unit test fails without the scope**, `a_pallet_s_only_parcel_outlives_both_its_readers`, and it alone
  (`mutations.log`). What the scope gives up, some five decodes in a long block of 4 KiB parcels, one a pallet, is seen in
  one test and no file ([2026-12-28](history/2026-12-28.md), "The last condition reviewed: 51.4.5 admitted"), and
  `tests/parcels_alive.rs` still passes 300 runs of 300, 24 at once.

## What the next slices inherit

- **51.4.6** reads against `runs/51.4.5-several-parcels/pgdt-now`, the tree it finds. Over `framed.dump.zst`, one parcel a
  pallet, what is dropped changed here and was not read again: the review's `several` stands for it, 129 decodes of 129
  in each of four runs.
- **51.8**: an open stream's blocks state no end, so its pieces past one read what the next block reads again, as
  `mid.sql.xz`'s do. Over pallets of several parcels the condition still drops such a first by use.
- **A decode's count needs no build that prints it** where a pallet is one parcel: the bytes a parse reads are its
  pallets' compressed bytes, and `walls.py` there prints them whole.

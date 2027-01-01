# P51.8.4 — An indexed entry's run holds the parcel it is in: notes

The read of an archive's compressed entry passes its reader's hold to the indexed source, so an `INSERT` run's piece keeps
the parcel it is in between two chunks there too. The rule is "D343" ([`decisions.md`](../design/decisions.md)); the code
is `crates/pgdt-io/src/source/entry/compressed.rs`, `RowsRead`.

- **It is reached by a run a stopped parse left unmapped past its entry's first pass.** While the pass runs, what it filed
  is kept while unread, and a run already mapped is one reader's (`KD268`).
- **What it cost was a few parcels, not one a piece**: over 50 parcels, three or four decoded again in pallets of several,
  and some ten from four readers up where a pallet is one. Counted by the test's census, and no figure.
- **A zstd run of 25 parcels shows nothing either way**, so `an_indexed_zstd_entry_s_run_is_decoded_once` reads 50. Each of
  the two tests fails with the hold taken out.
- **`ParcelCache::at_hand` finds a decode just begun** of a parcel dropped and viewed by nobody since, where a piece drew
  for a decode it then did not make.
- **An entry of a fetched archive still has no read that holds**, and its fold tells no place: P53's inbox.
